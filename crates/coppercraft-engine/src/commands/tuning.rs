//! Length tuning patterns after they were placed: list them, change their settings, delete them,
//! or turn them into plain tracks. `pcb.route.tune_length` and importing an Altium board make them.

use super::nettools::board_ref;
use super::pcb_route::{repour_crossed, rule_target};
use super::{Len, P, board_mut};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{self, Kind};
use coppercraft_model::tuning::{TargetFrom, Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle};
use coppercraft_model::{Id, Project, Shared};
use coppercraft_route::pattern::{self, Applied, Redraw};
use coppercraft_route::{PatternOptions, TuneOptions, Tuned};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&TUNING_LIST, &TUNING_SET, &TUNING_MATCH, &TUNING_DELETE, &TUNING_CONVERT]
}

/// The patterns `ids` name, each by its own id or by one of its tracks; the selection when none.
fn named(s: &Session, board: usize, ids: &[u64]) -> Result<Vec<Id>> {
    let b = board_ref(s, board)?;
    let picked: Vec<u64> = if ids.is_empty() { s.selection.iter().filter_map(|x| if let Sel::Board { board: k, id } = x { (*k == board).then_some(*id) } else { None }).collect() } else { ids.to_vec() };
    let mut out: Vec<Id> = vec![];
    for i in picked {
        match b.tuning(Id(i)).or_else(|| b.tuning_of(Id(i))) {
            Some(t) if out.contains(&t.id) => {}
            Some(t) => out.push(t.id),
            None if ids.is_empty() => {}
            None => return Err(Error::Refused(format!("{i} is not a length tuning pattern or a track of one (pcb.tuning.list has them; pcb.route.tune_length makes one)"))),
        }
    }
    if out.is_empty() {
        return Err(Error::Refused("give the `id` of a length tuning pattern (pcb.tuning.list has them), or select one".into()));
    }
    Ok(out)
}

#[derive(Deserialize)]
struct Pick {
    #[serde(default)]
    board: usize,
    id: Option<u64>,
    #[serde(default)]
    ids: Vec<u64>,
}

impl Pick {
    fn patterns(&self, s: &Session) -> Result<Vec<Id>> {
        named(s, self.board, &self.ids.iter().copied().chain(self.id).collect::<Vec<_>>())
    }
}

/// MatchedLengths rules CopperCraft could not check, as notes for `nets`. A rule whose scope it
/// cannot evaluate does not say which nets it covers, so it is always named; a delay rule whose
/// stack has no Dk names its nets and is named only when one of them is in hand.
pub(super) fn unchecked_length_notes(b: &pcb::Board, nets: &[pcb::NetId]) -> Vec<String> {
    coppercraft_drc::unchecked_lengths(b)
        .into_iter()
        .filter(|u| u.nets.as_ref().is_none_or(|known| known.iter().any(|n| nets.contains(n))))
        .map(|u| u.not_checked())
        .collect()
}

/// Add those notes to a command result under `unchecked_lengths`, when there are any.
pub(super) fn with_unchecked(mut out: Value, b: &pcb::Board, nets: &[pcb::NetId]) -> Value {
    let notes = unchecked_length_notes(b, nets);
    if !notes.is_empty() && let Some(o) = out.as_object_mut() {
        o.insert("unchecked_lengths".into(), json!(notes));
    }
    out
}

/// Put the bumps of tuned nets on the board, repour what they cross and keep them as patterns:
/// several nets tuned together (a pair) share one. The result for each net.
pub(super) fn apply_tuned(s: &mut Session, board: usize, tuned: &[Tuned], opts: &TuneOptions, form: &PatternOptions, how: (TargetFrom, TuningSize)) -> Result<Vec<Value>> {
    let refill = (s.refill_pours, s.lists_stale_pours());
    let mut done = vec![];
    let mut made: Vec<Vec<Id>> = vec![];
    let had = board_ref(s, board)?.clone();
    for t in tuned {
        let ids: Vec<Id> = (0..t.ids_needed()).map(|_| s.project.new_id()).collect();
        let b = board_mut(s, board)?;
        let was = b.clone();
        let new = t.apply(b, &mut ids.into_iter());
        let pours = repour_crossed(b, &was, refill.0, refill.1)?;
        done.push(json!({"net": b.net_name(t.net), "before": t.before, "after": t.after, "target": t.target, "short": (t.target - t.after).max(0), "bumps": t.bumps, "ids": new.iter().map(|i| i.0).collect::<Vec<_>>(), "changed": t.replace.iter().map(|(i, _)| i.0).collect::<Vec<_>>(), "repoured": pours.repoured, "stale_pours": pours.stale}));
        made.push(new);
    }
    uneven(&had, board_ref(s, board)?, &tuned.iter().map(|t| t.net).collect::<Vec<_>>())?;
    let lanes: Vec<Applied> = tuned.iter().zip(made.iter().map(Vec::as_slice)).collect();
    let patterns = with_ids(s, board, |b, fresh| Ok(pattern::keep(b, &lanes, opts, form, how, fresh)))?;
    for d in &mut done {
        d["patterns"] = json!(patterns.iter().map(|i| i.0).collect::<Vec<_>>());
    }
    Ok(done)
}

/// Make one pattern across the run `item` and its `from`/`to` point across, when they span an
/// unbranched run of tracks. None lets the ordinary tuning path run.
pub(super) fn apply_run(s: &mut Session, board: usize, net: pcb::NetId, opts: &TuneOptions, form: &PatternOptions, how: (TargetFrom, TuningSize)) -> Result<Option<Value>> {
    let refill = (s.refill_pours, s.lists_stale_pours());
    with_ids(s, board, |b, fresh| {
        let was = b.clone();
        let Some(r) = coppercraft_route::tune_run(b, net, opts, form, how, fresh).map_err(Error::Refused)? else { return Ok(None) };
        let pours = repour_crossed(b, &was, refill.0, refill.1)?;
        Ok(Some(json!({
            "net": b.net_name(net), "before": r.before, "after": r.after, "target": r.target, "short": r.short, "bumps": r.bumps,
            "ids": r.new_ids.iter().map(|i| i.0).collect::<Vec<_>>(), "changed": r.replaced.iter().map(|i| i.0).collect::<Vec<_>>(),
            "repoured": pours.repoured, "stale_pours": pours.stale, "patterns": [r.pattern.0],
        })))
    })
}

/// Run `f` on a board with a source of new ids.
fn with_ids<T>(s: &mut Session, board: usize, f: impl FnOnce(&mut pcb::Board, &mut dyn FnMut() -> Id) -> Result<T>) -> Result<T> {
    let mut next = s.project.next_id.max(1);
    let out = f(board_mut(s, board)?, &mut || {
        next += 1;
        Id(next - 1)
    })?;
    s.project.next_id = next;
    Ok(out)
}

fn describe(b: &pcb::Board, t: &Tuning) -> Value {
    let nets: Vec<Value> = t.lanes.iter().map(|l| {
        let n = b.lane_on(l).and_then(|x| x.0);
        json!({"net": n.and_then(|n| b.net_name(n)), "length": n.map(|n| coppercraft_drc::net_length(b, n)), "pattern_length": pattern::lane_length(b, l).round() as Coord})
    }).collect();
    let length = nets.iter().filter_map(|n| n["length"].as_i64()).max().unwrap_or(0);
    let mut v = serde_json::to_value(&t.settings).unwrap_or_default();
    let r = b.tuning_bounds(t);
    let run = t.lanes.first().and_then(|l| Some((l.base.first()?.a, l.base.last()?.b)));
    let bends: Vec<_> = t.lanes.first().map(|l| l.base.iter().skip(1).map(|s| [s.a.x, s.a.y]).collect()).unwrap_or_default();
    let layer = t.lanes.first().and_then(|l| b.lane_on(l)).map(|x| super::nettools::layer_label(b, x.1));
    let short = t.settings.target.map(|x| x - length);
    let more = json!({
        "id": t.id.0, "layer": layer, "nets": nets, "length": length, "difference": short.map(|x| -x), "short": short.map(|x| x.max(0)),
        "on_target": short.map(|x| x.abs() <= t.settings.tolerance.max(1_000)),
        "from": run.map(|r| [r.0.x, r.0.y]), "to": run.map(|r| [r.1.x, r.1.y]), "bends": bends, "bounds": [[r.min.x, r.min.y], [r.max.x, r.max.y]],
        "items": t.members().map(|m| m.0).collect::<Vec<_>>(),
    });
    if let (Some(v), Value::Object(more)) = (v.as_object_mut(), more) {
        v.extend(more);
    }
    v
}

cmd!(TUNING_LIST, "pcb.tuning.list", "List Tuning Patterns", "The length tuning patterns on the board (groups of bumps that make a net longer, placed here or read from an Altium or KiCad file). Each has its `id`, settings, the `items` it is made of, and each net's `length` against the `target`: `difference` is how much longer than the target it is (below 0: shorter), `short` how much is still missing. The bumps run `from` one point `to` another, round the corners in `bends` if there are any. `size` is \"auto\" when the amplitude and space are worked out to reach the target, and \"manual\" when they are fixed (as imported patterns are). Lengths are in nanometres.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: Pick = params("pcb.tuning.list", v)?;
        let b = board_ref(s, a.board)?;
        let only = if a.id.is_some() || !a.ids.is_empty() { Some(a.patterns(s)?) } else { None };
        let list: Vec<Value> = b.tunings.iter().filter(|t| only.as_ref().is_none_or(|o| o.contains(&t.id))).map(|t| describe(b, t)).collect();
        Ok(json!({"board": a.board, "patterns": list}))
    });

/// A word of `T` as the file has it, forgiving about case, spaces and dashes.
pub(super) fn word<T: serde::de::DeserializeOwned>(name: &str, v: &str, known: &str) -> Result<T> {
    let w = v.trim().to_lowercase().replace([' ', '-'], "_");
    serde_json::from_value(json!(w)).map_err(|_| Error::Refused(format!("{name} \"{v}\" is not {known}")))
}

/// A corner style by our name or Altium's: `pcb.route.tune_length` and `pcb.tuning.set` take
/// the same words.
pub(super) fn corners(name: &str) -> Result<TuningCorners> {
    let k = name.trim().to_lowercase().replace([' ', '-'], "_");
    match k.as_str() {
        "rounded" | "round" | "arcs" => Ok(TuningCorners::Rounded),
        "mitered_arcs" => Ok(TuningCorners::MiteredArcs),
        "45" | "45_degree" | "45_degrees" | "lines" | "mitered_lines" => Ok(TuningCorners::MiteredLines),
        "square" => Ok(TuningCorners::Square),
        _ => Err(Error::Refused(format!("corners \"{name}\" is not \"rounded\", \"45\" or \"square\" (or \"mitered_arcs\"/\"mitered_lines\")"))),
    }
}

#[derive(Deserialize)]
struct SetArgs {
    #[serde(default)]
    board: usize,
    id: Option<u64>,
    style: Option<String>,
    corners: Option<String>,
    size: Option<String>,
    amplitude: Option<Len>,
    #[serde(alias = "spacing")]
    space: Option<Len>,
    miter: Option<f64>,
    single_side: Option<bool>,
    side: Option<String>,
    clip: Option<bool>,
    target: Option<Len>,
    match_to: Option<String>,
    target_from: Option<String>,
    tolerance: Option<Len>,
    amplitude_step: Option<Len>,
    space_step: Option<Len>,
    from: Option<P>,
    to: Option<P>,
    slide: Option<Len>,
    #[serde(default)]
    keep_run: bool,
}

/// The nets a pattern's lanes are on.
fn pattern_nets(b: &pcb::Board, t: &Tuning) -> Vec<pcb::NetId> {
    t.lanes.iter().filter_map(|l| b.lane_on(l)?.0).collect()
}

/// The target the rules give pattern `t` now.
fn rules_target(b: &pcb::Board, t: &Tuning) -> Result<Coord> {
    // Without its bumps, or a net that they made the longest would be its own target.
    let mut flat = b.clone();
    pattern::straighten(&mut flat, t.id).map_err(Error::Refused)?;
    let groups = coppercraft_drc::length_groups(&flat);
    let nets = pattern_nets(b, t);
    let target = nets.iter().find_map(|x| rule_target(&groups, *x).transpose()).transpose()?;
    let notes = unchecked_length_notes(b, &nets);
    let extra = if notes.is_empty() { String::new() } else { format!("; {}", notes.join("; ")) };
    target.ok_or_else(|| Error::Refused(format!("no MatchedLengths rule CopperCraft can check covers this net: give a `target`, or make one with rules.set{extra}")))
}

/// The settings of pattern `t` with what `a` changes.
fn changed(b: &pcb::Board, t: &Tuning, a: &SetArgs) -> Result<TuningSettings> {
    let mut n = t.settings.clone();
    if let Some(k) = &a.style {
        n.style = word::<TuningStyle>("style", k, "\"accordion\", \"trombone\" or \"sawtooth\"")?;
    }
    if let Some(k) = &a.corners {
        n.corners = corners(k)?;
    }
    for (to, from) in [(&mut n.amplitude, &a.amplitude), (&mut n.space, &a.space), (&mut n.tolerance, &a.tolerance), (&mut n.amplitude_step, &a.amplitude_step), (&mut n.space_step, &a.space_step)] {
        if let Some(x) = from {
            *to = x.0;
        }
    }
    let typed = a.amplitude.is_some() || a.space.is_some();
    match a.size.as_deref().map(|w| word::<TuningSize>("size", w, "\"auto\" or \"manual\"")).transpose()? {
        Some(TuningSize::Auto) if typed => return Err(Error::Refused("size \"auto\" works out the amplitude and space itself: leave out `amplitude` and `space`, or give `size` \"manual\"".into())),
        Some(z) => n.size = z,
        None if typed => n.size = TuningSize::Manual,
        None => {}
    }
    if n.tolerance < 0 || n.amplitude_step <= 0 || n.space_step <= 0 {
        return Err(Error::Refused("the tolerance cannot be negative and the steps must be above 0".into()));
    }
    n.miter = a.miter.unwrap_or(n.miter);
    if !(0.0..=TuningCorners::MOST).contains(&n.miter) {
        return Err(Error::Refused(format!("miter {} is not from 0 to 50 percent (0 is square, 50 the most)", n.miter)));
    }
    n.single_side = a.single_side.unwrap_or(n.single_side);
    n.clip = a.clip.unwrap_or(n.clip);
    let nets = || t.lanes.iter().filter_map(|l| b.lane_on(l)?.0);
    let from = a.target_from.as_deref().map(|w| word::<TargetFrom>("target_from", w, "\"manual\", \"net\" or \"rules\"")).transpose()?;
    match (&a.target, &a.match_to, from) {
        (Some(_), Some(_), _) => return Err(Error::Refused("give either `target` or `match_to`, not both".into())),
        (Some(x), None, None | Some(TargetFrom::Manual)) => (n.target, n.target_from) = (Some(x.0), TargetFrom::Manual),
        (Some(_), None, Some(TargetFrom::Rules)) => return Err(Error::Refused("`target_from` \"rules\" reads the target from the rules: give it without `target`, or use `target_from` \"manual\"".into())),
        (Some(_), None, Some(TargetFrom::Net)) => return Err(Error::Refused("`target_from` \"net\" reads the target from `match_to`: leave out `target`".into())),
        (None, Some(m), None | Some(TargetFrom::Net)) => {
            let m = b.net(m).ok_or_else(|| Error::Refused(format!("no net {m} on the board (net names are case sensitive)")))?;
            if nets().any(|x| x == m) {
                return Err(Error::Refused("a pattern cannot match the net it is on: give another net to `match_to`".into()));
            }
            (n.target, n.target_from) = (Some(coppercraft_drc::net_length(b, m)), TargetFrom::Net);
        }
        (None, Some(_), Some(TargetFrom::Manual)) => return Err(Error::Refused("`target_from` \"manual\" needs a `target` length".into())),
        (None, Some(_), Some(TargetFrom::Rules)) => return Err(Error::Refused("`target_from` \"rules\" reads the target from the rules, not `match_to`: leave out `match_to`".into())),
        (None, None, Some(TargetFrom::Rules)) => {
            (n.target, n.target_from) = (Some(rules_target(b, t)?), TargetFrom::Rules);
        }
        (None, None, None | Some(TargetFrom::Manual)) => n.target_from = from.unwrap_or(n.target_from),
        (None, None, Some(TargetFrom::Net)) => return Err(Error::Refused("name the net to match in `match_to`".into())),
    }
    // Who gives a target wants the net that long, also where the bumps filled the run.
    let given = a.target.is_some() || a.match_to.is_some() || from == Some(TargetFrom::Rules);
    n.clip |= given && a.clip.is_none();
    Ok(n)
}

/// The length of the longest net of pattern `t`.
fn longest(b: &pcb::Board, t: &Tuning) -> Coord {
    t.lanes.iter().filter_map(|l| b.lane_on(l)?.0).map(|n| coppercraft_drc::net_length(b, n)).max().unwrap_or(0)
}

/// A length in mm to the micrometre, without trailing zeros.
fn plain_mm(v: Coord) -> String {
    format!("{} mm", format!("{:.3}", v as f64 / 1e6).trim_end_matches('0').trim_end_matches('.'))
}

/// Refuse bumps that leave the two nets of a pair further apart in length than they were and than
/// the pair's tolerance allows: the inner and outer lane round a corner differently.
fn uneven(was: &pcb::Board, now: &pcb::Board, nets: &[pcb::NetId]) -> Result<()> {
    let [a, b] = *nets else { return Ok(()) };
    let Some(pair) = coppercraft_route::pairs(now).into_iter().find(|p| [(p.pos, p.neg), (p.neg, p.pos)].contains(&(a, b))) else { return Ok(()) };
    let Some(tolerance) = coppercraft_route::pair_rules(now, &pair, None).tolerance else { return Ok(()) };
    let apart = |x: &pcb::Board| (coppercraft_drc::net_length(x, a) - coppercraft_drc::net_length(x, b)).abs();
    let (before, after) = (apart(was), apart(now));
    if after <= tolerance + pattern::NEAR || after <= before + pattern::NEAR {
        return Ok(());
    }
    let name = |n| now.net_name(n).unwrap_or("?");
    Err(Error::Refused(format!("These bumps would leave {} and {} {} apart in length, over the pair's {} tolerance: use rounded corners or another size. Nothing was changed.", name(a), name(b), plain_mm(after), plain_mm(tolerance))))
}

/// Whether `to` differs from `was` only in what the panel shows, so there is nothing to draw. A
/// size that is no longer worked out stays what it is.
fn same_shape(to: &TuningSettings, was: &TuningSettings) -> bool {
    let plain = |x: &TuningSettings| TuningSettings { size: TuningSize::Manual, target_from: TargetFrom::Manual, tolerance: 0, amplitude_step: 0, space_step: 0, ..x.clone() };
    plain(to) == plain(was) && (to.size == was.size || to.size == TuningSize::Manual)
}

/// Refuse to redraw or remove the patterns `ids` while any of their copper is locked.
fn unlocked(b: &pcb::Board, ids: &[Id]) -> Result<()> {
    let held = b.tunings.iter().filter(|t| ids.contains(&t.id)).flat_map(Tuning::members).find(|m| b.is_locked(*m));
    held.map_or(Ok(()), |m| Err(super::locked_item_error(b, m)))
}

/// Move the run of pattern `t` `by` along its track, with its length, side and shape.
fn slide(s: &mut Session, board: usize, t: &Tuning, by: f64) -> Result<Value> {
    let before = board_ref(s, board)?.clone();
    let was = longest(&before, t);
    // One that fills its run would take all it finds where it goes: it keeps the length it has.
    // One short of its target still grows.
    let length = (!t.settings.clip).then_some(was);
    // One try from where the pattern started; a try that does not fit leaves nothing behind.
    let attempt = |s: &mut Session, by: f64| -> Result<Option<Value>> {
        let Some(run) = pattern::slid(&before, t, by) else { return Ok(None) };
        let out = draw(s, board, t.id, &Redraw { settings: t.settings.clone(), run: Some(run), side: None, reach: false, hold: true, length });
        let short = out.and_then(|out| {
            let now = out["pattern"]["length"].as_i64().unwrap_or(0);
            if now + t.settings.tolerance.max(pattern::NEAR) < was {
                let mm = |v: Coord| format!("{:.3}mm", v as f64 / 1e6);
                return Err(Error::Refused(format!("no room for the bumps there: the net would be {} long, {} shorter than it is", mm(now), mm(was - now))));
            }
            Ok(out)
        });
        if short.is_err() {
            *board_mut(s, board)? = before.clone();
        }
        short.map(Some)
    };
    let refused = match attempt(s, by) {
        Ok(Some(out)) => return Ok(out),
        Ok(None) => return Ok(json!({"pattern": describe(&before, t), "redrawn": false, "note": "the pattern only slides along its track, and is at the end of it that way"})),
        Err(e) => e,
    };
    // No room that far: stop at the last place there is room for the bumps, to 0.1 mm.
    let (mut fits, mut not) = (0.0_f64, by);
    let mut found = None;
    while (not - fits).abs() > 100_000.0 {
        let half = (fits + not) / 2.0;
        match attempt(s, half) {
            Ok(Some(out)) => {
                (fits, found) = (half, Some((out, board_ref(s, board)?.clone())));
                *board_mut(s, board)? = before.clone();
            }
            _ => not = half,
        }
    }
    let Some((out, drawn)) = found else { return Err(refused) };
    *board_mut(s, board)? = drawn;
    Ok(out)
}

/// Draw pattern `t` in the new style of `settings`, with sizes that suit it, on its run (or the
/// free straight track beside it) and side, as long as its net is now (its target, where it is
/// matched to that).
fn restyle(s: &mut Session, board: usize, t: &Tuning, settings: TuningSettings, run: Option<(Point, Point)>, side: Option<i8>) -> Result<Value> {
    let was = longest(board_ref(s, board)?, t);
    let mut to = settings.clone();
    (to.target, to.clip) = (Some(settings.target.filter(|x| (x - was).abs() <= settings.tolerance.max(pattern::NEAR)).unwrap_or(was)), true);
    let near = settings.tolerance.max(pattern::NEAR);
    let mut out = match draw(s, board, t.id, &Redraw { settings: to.clone(), run, side, reach: false, hold: false, length: None }) {
        Ok(out) => out,
        Err(e) => {
            // How far this style gets when it takes what fits. The command fails either way, so
            // nothing of this drawing is kept.
            to.clip = false;
            let picked = s.selection.clone();
            let fits = draw(s, board, t.id, &Redraw { settings: to, run, side, reach: false, hold: false, length: None });
            // The trial took from the selection what it does not draw, and the rollback leaves that.
            s.selection = picked;
            let long = longest(board_ref(s, board)?, t);
            if fits.is_err() || long + near >= was {
                return Err(e);
            }
            let style = match settings.style {
                TuningStyle::Accordion => "an accordion",
                TuningStyle::Trombone => "a trombone",
                TuningStyle::Sawtooth => "a sawtooth",
            };
            return Err(Error::Refused(format!("No room for {style} that reaches {}. The longest that fits is {}, {} short. Nothing was changed.", plain_mm(was), plain_mm(long), plain_mm(was - long))));
        }
    };
    // What was aimed at for this drawing is not a new target.
    if let Some(x) = board_mut(s, board)?.tunings.iter_mut().find(|x| x.id == t.id) {
        (x.settings.target, x.settings.target_from, x.settings.clip) = (settings.target, settings.target_from, settings.clip);
        let now = x.clone();
        out["pattern"] = describe(board_ref(s, board)?, &now);
        let long = longest(board_ref(s, board)?, &now);
        out["short"] = json!(settings.target.map_or(0, |t| (t - long).max(0)));
    }
    Ok(out)
}

/// A move of nothing but patterns' own tracks slides each along its track, as anything else
/// would pull it off. None when `items` is anything but all the tracks of whole patterns.
pub(super) fn slide_moved(s: &mut Session, items: &[Sel], d: Point) -> Result<Option<Value>> {
    let mut moved: Vec<(usize, Id)> = vec![];
    for i in items {
        let Sel::Board { board, id } = *i else { return Ok(None) };
        let Some(t) = s.project.boards.get(board).and_then(|b| b.tuning_of(Id(id))) else { return Ok(None) };
        if !moved.contains(&(board, t.id)) {
            moved.push((board, t.id));
        }
    }
    // Part of one pattern's tracks is an edit of a bump, not a move of the pattern.
    let picked: std::collections::HashSet<(usize, Id)> = items.iter().filter_map(|i| if let Sel::Board { board, id } = *i { Some((board, Id(id))) } else { None }).collect();
    let whole = moved.iter().all(|&(board, id)| s.project.boards[board].tuning(id).is_some_and(|t| t.members().all(|m| picked.contains(&(board, m)))));
    if moved.is_empty() || !whole {
        return Ok(None);
    }
    super::drag::refuse_locked(s, items)?;
    let mut slid = vec![];
    for (board, id) in moved {
        let b = board_ref(s, board)?;
        let t = b.tuning(id).cloned().ok_or_else(|| Error::Refused("the pattern is gone".into()))?;
        let by = pattern::along_track(b, &t, d).unwrap_or(0.0);
        slid.push(slide(s, board, &t, by)?);
    }
    Ok(Some(json!({"slid": slid})))
}

/// Which side of a track the bumps go: +1 for the left.
pub(super) fn side(name: Option<&str>) -> Result<Option<i8>> {
    match name {
        None => Ok(None),
        Some("left") => Ok(Some(1)),
        Some("right") => Ok(Some(-1)),
        Some(x) => Err(Error::Refused(format!("side {x} is not \"left\" or \"right\""))),
    }
}

/// Draw pattern `id` again and repour what it crosses; the command's result.
fn draw(s: &mut Session, board: usize, id: Id, want: &Redraw) -> Result<Value> {
    let refill = (s.refill_pours, s.lists_stale_pours());
    let (r, pours) = with_ids(s, board, |b, fresh| {
        let was = b.clone();
        let r = pattern::redraw(b, id, want, fresh).map_err(Error::Refused)?;
        if let Err(e) = uneven(&was, b, &r.nets.iter().map(|n| n.0).collect::<Vec<_>>()) {
            *b = was;
            return Err(e);
        }
        Ok((r, repour_crossed(b, &was, refill.0, refill.1)?))
    })?;
    let b = board_ref(s, board)?;
    let mut out = json!({
        "pattern": b.tuning(id).map(|t| describe(b, t)), "redrawn": r.bumps > 0, "bumps": r.bumps, "short": r.short,
        "nets": r.nets.iter().map(|(n, before, after)| json!({"net": b.net_name(*n), "before": before, "after": after})).collect::<Vec<_>>(),
        "repoured": pours.repoured, "stale_pours": pours.stale,
    });
    // Bumps that fill the run end where that does.
    let (length, off) = (out["pattern"]["length"].as_i64(), out["pattern"]["difference"].as_i64());
    if let (false, false, Some(length), Some(off)) = (want.settings.clip, out["pattern"]["on_target"] == true, length, off) {
        let mm = |v: Coord| format!("{:.3}mm", v as f64 / 1e6);
        out["message"] = json!(format!("the net is {} long now, {} {} than its {} target: with `clip` false the bumps fill the run whatever the target. Give the `target` to end there", mm(length), mm(off.abs()), if off > 0 { "longer" } else { "shorter" }, mm(length - off)));
    }
    let out = with_unchecked(out, b, &r.nets.iter().map(|(n, _, _)| *n).collect::<Vec<_>>());
    keep_selected(s);
    Ok(out)
}

/// The one pattern `id` names, or the selected one.
fn one(s: &Session, board: usize, id: Option<u64>) -> Result<Tuning> {
    let ids = named(s, board, &id.into_iter().collect::<Vec<_>>())?;
    let [id] = ids[..] else { return Err(Error::Refused("select one length tuning pattern, or give its `id`".into())) };
    board_ref(s, board)?.tuning(id).cloned().ok_or_else(|| Error::Refused("the pattern is gone".into()))
}

cmd!(TUNING_SET, "pcb.tuning.set", "Tuning Pattern Properties", "Change a length tuning pattern and draw it again (`id`: the pattern or one of its tracks). `style` is \"accordion\", \"trombone\" or \"sawtooth\". `size` is \"auto\" (as new patterns have unless an `amplitude` or `spacing` was given when it was made) when the amplitude, space and number of bumps are worked out to reach the target, starting from amplitudes of four track widths (ten for a trombone) and spaces of three track widths, again at each change made here; it is \"manual\" when the amplitude and space are fixed. Giving an `amplitude` (how far the bumps stand out) or a `space` (copper to copper, between their legs) sets `size` to \"manual\" and keeps both values (the one given and the other as it was), so later target changes keep them and only change the number of bumps. Giving `size` \"auto\" works them out again, and must not be given with `amplitude` or `space` (leave them out); `size` \"manual\" without either keeps the size as it is. `corners` is \"rounded\", \"45\" or \"mitered_lines\" (45 degree lines), \"mitered_arcs\" or \"square\", `miter` the size of cut corners in percent of the distance between legs (0 is square, 50 the most). Accordion and sawtooth bumps alternate sides when `single_side` is false and there is room (a trombone is one wide U); `side` (\"left\" or \"right\" of its direction) moves them. The length comes from `target`, a net to `match_to` (as long as that net is now: give it again when that net changes), or `target_from: \"rules\"` (the longest net of its MatchedLengths rule); `target_from` can also be given as \"manual\" (with `target`) or \"net\" (with `match_to`), and no rule covering the pattern refuses rather than falling back; with `clip` false the bumps fill the run whatever the target, and `message` says how far from it that is; giving a target turns `clip` on again. `from` and `to` move or resize the run along its straight track, and round the bends it already goes round; what they leave out becomes plain track. `slide` moves the whole run that far along its track toward its end (negative: toward its start), with its length, side and shape, and stops where the straight track ends; moving all of a pattern's tracks and nothing else (edit.move, pcb.drag) slides it the same way. Another `style` without an `amplitude` or `space` works out sizes that suit it (`size` \"auto\"), keeping the side and the net's length, and using free straight track beside the run if it needs to; when that has no room it is refused and the old bumps stay. `keep_run` true is for changing the height alone: the ends stay where they are and the bumps on the side they are on, and it takes what fits, even short of the target. The bumps keep the clearance rules. A pattern that goes round a bend gets bumps on each straight part of its run, and goes on over the straight track before and after it when it needs more room. An imported pattern that is short of its target keeps the length it has until its target or size is changed, and `short` says how much is missing; one with `clip` false keeps it too, until its target, size, run or `clip` is changed. Other corners or another style that have no room for that length are refused. `redrawn` is false when the bumps it has already do what is asked for. A change that has no room, or would miss the target, is refused with the reason and changes nothing. A MatchedLengths rule that could not be checked is named in `unchecked_lengths` with its reason and fix; when a target from the rules finds none, the refusal does too.", edits: true,
    example: json!({"board": 0, "id": 40, "amplitude": "0.8mm", "space": "0.3mm", "corners": "mitered_arcs", "miter": 35}),
    run: |s, v| {
        let a: SetArgs = params("pcb.tuning.set", v)?;
        let t = one(s, a.board, a.id)?;
        let id = t.id;
        unlocked(board_ref(s, a.board)?, &[id])?;
        if let Some(by) = &a.slide {
            if a.from.is_some() || a.to.is_some() {
                return Err(Error::Refused("`slide` moves the whole run: leave out `from` and `to`".into()));
            }
            return slide(s, a.board, &t, by.0 as f64);
        }
        let mut settings = changed(board_ref(s, a.board)?, &t, &a)?;
        // Sizes belong to the style they were made for: another style works out its own.
        let restyled = settings.style != t.settings.style && a.amplitude.is_none() && a.space.is_none();
        if restyled && a.size.is_none() {
            settings.size = TuningSize::Auto;
        }
        let side = side(a.side.as_deref())?;
        let run = if a.from.is_some() || a.to.is_some() || a.keep_run {
            let base = t.lanes.first().and_then(|l| Some((l.base.first()?.a, l.base.last()?.b))).ok_or_else(|| Error::Refused("this pattern does not say what track it replaced".into()))?;
            Some((a.from.map_or(base.0, P::pt), a.to.map_or(base.1, P::pt)))
        } else {
            None
        };
        if restyled && settings.size == TuningSize::Auto && !a.keep_run {
            let side = side.or_else(|| board_ref(s, a.board).ok().and_then(|b| pattern::side_of(b, &t)));
            return restyle(s, a.board, &t, settings, run, side);
        }
        // An auto pattern that a new tolerance makes too short or long is fitted again.
        let off = settings.size == TuningSize::Auto && settings.clip && settings.tolerance != t.settings.tolerance && {
            let length = longest(board_ref(s, a.board)?, &t);
            settings.target.is_some_and(|x| (x - length).abs() > settings.tolerance.max(pattern::NEAR))
        };
        if run.is_none() && side.is_none() && !off && same_shape(&settings, &t.settings) {
            if settings != t.settings && let Some(t) = board_mut(s, a.board)?.tunings.iter_mut().find(|t| t.id == id) {
                t.settings = settings;
            }
            let b = board_ref(s, a.board)?;
            let nets = pattern_nets(b, &t);
            return Ok(with_unchecked(json!({"pattern": b.tuning(id).map(|t| describe(b, t)), "redrawn": false}), b, &nets));
        }
        let reach = settings.clip && !t.settings.clip && settings.target.is_some();
        draw(s, a.board, id, &Redraw { settings, run, side, reach, hold: a.keep_run, length: None })
    });

cmd!(TUNING_MATCH, "pcb.tuning.match_target", "Match Target", "Fit a length tuning pattern (`id`: the pattern or one of its tracks) to its target again. Other tracks of its net changing never changes a pattern by itself: `difference` in pcb.tuning.list shows how far off it is, and this puts it right. A target from the rules is read again first; the length of a net given in `match_to` is not (give it again with pcb.tuning.set). A pattern of `size` \"auto\" gets the size that reaches the target; a \"manual\" one keeps its amplitude and space, and gets more or fewer bumps. When there is no room to reach the target it is refused, with how much is missing, and nothing changes. A MatchedLengths rule that could not be checked is named in `unchecked_lengths` with its reason and fix; when a target from the rules finds none, the refusal does too.", edits: true,
    example: json!({"board": 0, "id": 40}),
    run: |s, v| {
        let a: Pick = params("pcb.tuning.match_target", v)?;
        let t = one(s, a.board, a.id)?;
        let b = board_ref(s, a.board)?;
        unlocked(b, &[t.id])?;
        let nets = pattern_nets(b, &t);
        let mut settings = t.settings.clone();
        if settings.target_from == TargetFrom::Rules {
            settings.target = Some(rules_target(b, &t)?);
        }
        let target = settings.target.ok_or_else(|| Error::Refused("this pattern has no target: give one with pcb.tuning.set".into()))?;
        let length = longest(b, &t);
        if (length - target).abs() <= pattern::NEAR && settings == t.settings {
            return Ok(with_unchecked(json!({"pattern": describe(b, &t), "redrawn": false}), b, &nets));
        }
        settings.clip = true;
        draw(s, a.board, t.id, &Redraw { settings, run: None, side: None, reach: true, hold: false, length: None })
    });

/// Take patterns off the board and put their straight tracks back; what was made straight.
fn straighten(b: &mut pcb::Board, ids: &[Id], refill: (bool, bool)) -> Result<Value> {
    let was = b.clone();
    let mut tracks = vec![];
    for id in ids {
        tracks.extend(pattern::straighten(b, *id).map_err(Error::Refused)?.into_iter().flat_map(|x| x.tracks).map(|t| t.0));
    }
    let pours = repour_crossed(b, &was, refill.0, refill.1)?;
    Ok(json!({"tracks": tracks, "repoured": pours.repoured, "stale_pours": pours.stale}))
}

cmd!(TUNING_DELETE, "pcb.tuning.delete", "Delete Pattern", "Delete length tuning patterns (`id`, `ids` or the selection): the bumps go and one straight track takes their place (one for each part of a run that goes round a bend), so the net stays connected at the length it had before tuning. `tracks` in the result are the straight tracks.", edits: true,
    example: json!({"board": 0, "id": 40}),
    run: |s, v| {
        let a: Pick = params("pcb.tuning.delete", v)?;
        let ids = a.patterns(s)?;
        let refill = (s.refill_pours, s.lists_stale_pours());
        unlocked(board_ref(s, a.board)?, &ids)?;
        let b = board_mut(s, a.board)?;
        let mut out = straighten(b, &ids, refill)?;
        out["deleted"] = json!(ids.iter().map(|i| i.0).collect::<Vec<_>>());
        keep_selected(s);
        Ok(out)
    });

cmd!(TUNING_CONVERT, "pcb.tuning.convert", "Convert to Tracks", "Turn length tuning patterns (`id`, `ids` or the selection) into free tracks and arcs, as Altium's Explode Length Tuning to Free Primitives. The copper does not change, but the pattern's settings are gone and it can no longer be redrawn.", edits: true,
    example: json!({"board": 0, "id": 40}),
    run: |s, v| {
        let a: Pick = params("pcb.tuning.convert", v)?;
        let ids = a.patterns(s)?;
        let b = board_mut(s, a.board)?;
        let free: Vec<u64> = b.tunings.iter().filter(|t| ids.contains(&t.id)).flat_map(Tuning::members).map(|m| m.0).collect();
        b.tunings.retain(|t| !ids.contains(&t.id));
        Ok(json!({"converted": ids.iter().map(|i| i.0).collect::<Vec<_>>(), "items": free}))
    });

/// Take what is no longer on its board out of the selection.
fn keep_selected(s: &mut Session) {
    let boards = &s.project.boards;
    s.selection.retain(|x| if let Sel::Board { board, id } = x { boards.get(*board).is_some_and(|b| b.items.iter().any(|i| i.id.0 == *id) || b.components.iter().any(|c| c.id.0 == *id)) } else { true });
}

/// What an edit did to one pattern's copper.
enum Fate {
    Same,
    Moved(Point),
    Width(Coord),
    /// All of it is gone.
    Gone,
    /// Some of it changed on its own.
    Broken,
}

/// Whether each lane's copper is on one net, another one for each lane.
fn own_nets(t: &Tuning, now: &HashMap<Id, &pcb::Item>) -> bool {
    let nets: Vec<HashSet<Option<pcb::NetId>>> = t.lanes.iter().map(|l| l.members.iter().filter_map(|m| now.get(m)).map(|i| i.net).collect()).collect();
    nets.iter().all(|n| n.len() == 1 && !n.contains(&None)) && nets.iter().skip(1).all(|n| nets.first() != Some(n))
}

fn fate(t: &Tuning, old: &HashMap<Id, &pcb::Item>, new: &HashMap<Id, &pcb::Item>) -> Fate {
    let (mut by, mut width, mut left, mut on) = (None, None, 0, None);
    let mut broken = own_nets(t, old) && !own_nets(t, new);
    for m in t.members() {
        let (Some(a), b) = (old.get(&m), new.get(&m)) else { return Fate::Same };
        let Some(b) = b else { continue };
        left += 1;
        let (d, w, l) = match (&a.kind, &b.kind) {
            (Kind::Track { a: p, b: q, width: w, .. }, Kind::Track { a: r, b: s, width: v, layer }) if *q - *p == *s - *r => (*r - *p, (*w != *v).then_some(*v), *layer),
            (Kind::Arc { arc: p, width: w, .. }, Kind::Arc { arc: r, width: v, layer }) if (p.radius, p.start, p.sweep) == (r.radius, r.start, r.sweep) => (r.centre - p.centre, (*w != *v).then_some(*v), *layer),
            _ => return Fate::Broken,
        };
        broken |= *by.get_or_insert(d) != d || *width.get_or_insert(w) != w || *on.get_or_insert(l) != l;
    }
    match (by, width.flatten()) {
        _ if left == 0 => Fate::Gone,
        _ if broken || left < t.members().count() => Fate::Broken,
        (Some(d), Some(w)) if d == Point::default() => Fate::Width(w),
        (Some(_), Some(_)) => Fate::Broken,
        (Some(d), None) if d != Point::default() => Fate::Moved(d),
        _ => Fate::Same,
    }
}

/// After an edit, keep each pattern true to its copper: one that moved whole, or whose tracks all
/// took a new width or layer, stays a pattern; one with a track moved, rerouted or taken away on its own
/// becomes plain tracks, and the result says so.
pub(crate) fn after_edit(before: &Project, after: &mut Project, result: &mut Value) {
    let mut notes = vec![];
    for b in &mut after.boards {
        let Some(old) = before.boards.iter().find(|o| o.id == b.id) else { continue };
        if b.tunings.is_empty() || Shared::same(b, old) {
            continue;
        }
        // A pattern a command made or drew again is as it should be.
        let kept: Vec<&Tuning> = b.tunings.iter().filter(|t| old.tuning(t.id).is_some_and(|o| o.lanes == t.lanes)).collect();
        let ids: HashSet<Id> = kept.iter().flat_map(|t| t.members()).collect();
        let copper = |b: &'_ pcb::Board| -> HashMap<Id, pcb::Item> { b.items.iter().filter(|i| ids.contains(&i.id)).map(|i| (i.id, (**i).clone())).collect() };
        let (was, now) = (copper(old), copper(b));
        let (was, now) = (was.iter().map(|(k, v)| (*k, v)).collect(), now.iter().map(|(k, v)| (*k, v)).collect());
        let fates: Vec<(Id, Fate)> = kept.iter().map(|t| (t.id, fate(t, &was, &now))).filter(|f| !matches!(f.1, Fate::Same)).collect();
        for (id, f) in fates {
            let Some(k) = b.tunings.iter().position(|t| t.id == id) else { continue };
            match f {
                Fate::Same => {}
                Fate::Moved(d) => b.tunings[k].shift(d),
                Fate::Width(w) => {
                    let t = &mut b.tunings[k];
                    // The legs stay where they are, so the space between them changes.
                    let more = t.lanes.first().and_then(|l| l.base.first()).map_or(0, |s| w - s.width);
                    t.settings.space = (t.settings.space - more).max(1);
                    t.lanes.iter_mut().flat_map(|l| &mut l.base).for_each(|s| s.width = w);
                }
                Fate::Gone => drop(b.tunings.remove(k)),
                Fate::Broken => {
                    let t = b.tunings.remove(k);
                    let nets: Vec<&str> = t.lanes.iter().filter_map(|l| b.net_name(b.lane_on(l)?.0?)).collect();
                    notes.push(format!("length tuning pattern {} on {} is plain tracks now: its tracks were changed by hand (to change the pattern use pcb.tuning.set, to remove it pcb.tuning.delete)", id.0, if nets.is_empty() { "the board".into() } else { nets.join(" and ") }));
                }
            }
        }
    }
    if let (false, Value::Object(r)) = (notes.is_empty(), result) {
        r.insert("tuning_patterns".into(), json!(notes));
    }
}
