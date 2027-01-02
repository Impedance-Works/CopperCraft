//! Where a length tuning target comes from: the user's choice of a typed length, another net's
//! routed length, or the MatchedLengths rule that covers the net. The rows live in Properties,
//! beside the panel's other choice controls.

use super::prop_rows as rows;
use super::tool_rows;
use super::tune_tool::{Edit, Mode, Target, Tune};
use coppercraft_model::Id;
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb::{Board, NetId};
use coppercraft_model::tuning::{TargetFrom, TuningSettings};
use egui::Ui;

const TARGET_CHOICES: [(TargetFrom, &str, &str); 3] = [
    (TargetFrom::Manual, "Manual", "Type the target length. It wins even when a rule covers the net"),
    (TargetFrom::Net, "From net", "The routed length of another net; in pair tuning, a net of another pair"),
    (TargetFrom::Rules, "From rules", "The length the MatchedLengths rule that covers the net gives"),
];

/// What typing a target length in Properties will accept, or what to type instead.
pub(super) fn manual_error(typed: &str) -> Option<String> {
    let t = typed.trim();
    if t.is_empty() {
        return Some("Type a Target length, for example 25mm or 1000mil.".into());
    }
    let Some(v) = super::tools::len(t) else {
        return Some(format!("Target {t} is not a length: type 25mm or 1000mil."));
    };
    (v < 0).then(|| format!("Target {t} is negative: type a length of 0 or more, such as 25mm or 1000mil."))
}

/// Which source the row shows as chosen: the explicit choice, a typed target, or the source the
/// last track took from the default.
pub(super) fn shown_source(t: &Tune) -> TargetFrom {
    if let Some(x) = t.target_from {
        return x;
    }
    if !t.target.trim().is_empty() {
        return TargetFrom::Manual;
    }
    t.start.as_ref().map_or(TargetFrom::Rules, |s| s.from)
}

/// The source for a track about to be tuned: an explicit choice wins, and a typed length is manual.
pub(super) fn choice_for_tune(t: &Tune) -> Option<TargetFrom> {
    t.target_from.or_else(|| (!t.target.trim().is_empty()).then_some(TargetFrom::Manual))
}

/// The length `net` is tuned to, from `chose` (None is the default: rules if one covers the net,
/// else the pair partner for one net), typed length or `match_to` net. No fallback when the
/// chosen source has nothing to give.
pub(super) fn resolve_target(b: &Board, net: NetId, mode: Mode, chose: Option<TargetFrom>, typed: &str, match_to: &str) -> Result<Target, String> {
    let name = b.net_name(net).unwrap_or("?");
    let pair = coppercraft_route::pairs(b).into_iter().find(|p| p.pos == net || p.neg == net);
    let partner = pair.as_ref().map(|p| (p.name.clone(), if p.pos == net { p.neg } else { p.pos }));
    if mode != Mode::Single && pair.is_none() {
        return Err(format!("{name} is not in a differential pair; Interactive Length Tuning (T,R) tunes a single net"));
    }
    let groups = coppercraft_drc::length_groups(b);
    let group = groups.iter().find_map(|g| Some((g, g.net(net)?)));
    let known = |g: &coppercraft_drc::LengthGroup, n: &coppercraft_drc::GroupNet| n.target.clone().map_err(|e| format!("MatchedLengths {} matches nets by delay, which is not known on this board: {e}; or type a Target in Properties (Tab)", g.rule));
    let pair_tol = pair.as_ref().and_then(|p| coppercraft_route::pair_rules(b, p, None).tolerance);
    let t = |length, tolerance, source: String, from: TargetFrom, match_to| Target { length, tolerance, source, pair: partner.clone(), from, match_to };
    if mode == Mode::Skew
        && let Some((_, other)) = partner.clone()
    {
        // A rule in delay units says how long this net must be to take as long as its partner.
        let timed = groups.iter().filter(|g| g.by_delay && g.pair.is_some()).find_map(|g| Some((g, g.net(net)?)));
        let (length, tol, from, m) = match timed {
            Some((g, n)) => (known(g, n)?, n.tolerance, TargetFrom::Rules, None),
            None => (coppercraft_drc::net_length(b, other), pair_tol, TargetFrom::Net, Some(b.net_name(other).unwrap_or("?").to_string())),
        };
        return Ok(t(length, tol, format!("partner {}", b.net_name(other).unwrap_or("?")), from, m));
    }
    let chose = chose.or_else(|| (!typed.trim().is_empty()).then_some(TargetFrom::Manual));
    let Some(chose) = chose else {
        // The default: from the rule when one covers the net, else what tuning always did.
        if let Some((g, n)) = group {
            return Ok(t(known(g, n)?, n.tolerance, format!("MatchedLengths {}", g.rule), TargetFrom::Rules, None));
        }
        return match &partner {
            Some((_, other)) if mode == Mode::Single => {
                let other_name = b.net_name(*other).unwrap_or("?").to_string();
                Ok(t(coppercraft_drc::net_length(b, *other), pair_tol, format!("partner {other_name}"), TargetFrom::Net, Some(other_name)))
            }
            Some(_) => Err(format!("no MatchedLengths rule covers {name}: type a Target or choose From net in Properties (Tab) for the pair to reach")),
            None => Err(format!("no MatchedLengths rule covers {name} and it has no pair partner: type a Target in Properties (Tab)")),
        };
    };
    match chose {
        TargetFrom::Manual => {
            if let Some(why) = manual_error(typed) {
                return Err(format!("{name}: {}", sentence(&why)));
            }
            let tlen = super::tools::len(typed.trim()).unwrap_or(0);
            let tol = group.and_then(|(_, n)| n.tolerance).or(pair_tol);
            Ok(t(tlen, tol, "typed".into(), TargetFrom::Manual, None))
        }
        TargetFrom::Rules => {
            let (g, n) = group.ok_or_else(|| format!("no MatchedLengths rule covers {name}: choose Manual or From net in Properties (Tab), or add one in Design > Rules"))?;
            Ok(t(known(g, n)?, n.tolerance, format!("MatchedLengths {}", g.rule), TargetFrom::Rules, None))
        }
        TargetFrom::Net => {
            let m = match_to.trim();
            if m.is_empty() {
                return Err(format!("choose a net to match {name} in Properties (Tab)"));
            }
            let mn = b.net(m).ok_or_else(|| format!("no net {m} on the board (net names are case sensitive)"))?;
            if mn == net {
                return Err(format!("{name} cannot match itself: choose another net in Properties (Tab)"));
            }
            if mode == Mode::Pair
                && let Some((_, other)) = &partner
                && mn == *other
            {
                return Err(format!("{name} and {} are the same pair: in pair tuning choose a net of another pair in Properties (Tab)", b.net_name(*other).unwrap_or("?")));
            }
            let mname = b.net_name(mn).unwrap_or("?").to_string();
            let tol = group.and_then(|(_, n)| n.tolerance).or(pair_tol);
            Ok(t(coppercraft_drc::net_length(b, mn), tol, format!("net {mname}"), TargetFrom::Net, Some(mname)))
        }
    }
}

fn sentence(text: &str) -> String {
    let mut all = text.chars();
    all.next().map_or_else(String::new, |c| c.to_lowercase().chain(all).collect())
}

/// The nets the target net dropdown offers: all nets but `exclude`, or, in pair tuning, only
/// nets that belong to another pair.
pub(super) fn target_nets(b: Option<&Board>, exclude: &[NetId], other_pairs_only: bool) -> Vec<String> {
    let Some(b) = b else { return vec![] };
    let paired: Vec<NetId> = if other_pairs_only { coppercraft_route::pairs(b).into_iter().flat_map(|p| [p.pos, p.neg]).collect() } else { vec![] };
    b.nets.iter().enumerate().filter_map(|(i, n)| {
        let id = NetId(i as u32);
        (!exclude.contains(&id) && (!other_pairs_only || paired.contains(&id))).then_some(n.name.clone())
    }).collect()
}

fn pick_net(ui: &mut Ui, label: &str, tip: &str, selected: Option<&str>, nets: &[String]) -> Option<String> {
    let mut picked = None;
    rows::row(ui, label, tip, |ui| {
        rows::dropdown(ui, ui.available_width(), selected.unwrap_or("Choose a net"), |ui| {
            for n in nets {
                if ui.selectable_label(selected == Some(n.as_str()), n).clicked() {
                    picked = Some(n.clone());
                }
            }
        });
    });
    picked
}

fn shown_net(t: &Tune) -> Option<String> {
    if !t.match_to.trim().is_empty() {
        return Some(t.match_to.clone());
    }
    t.start.as_ref().and_then(|s| s.match_to.clone())
}

/// Properties for a new pattern's target: where it comes from, its length, and the net when another
/// net gives it.
pub(super) fn placing_controls(ui: &mut Ui, t: &mut Tune, b: Option<&Board>, focus: bool, mm: bool) {
    let shown = if t.target_from.is_some() || !t.target.trim().is_empty() { Some(shown_source(t)) } else { t.start.as_ref().map(|s| s.from) };
    let mut chosen: Option<TargetFrom> = None;
    let mut picked = false;
    rows::row(ui, "Target from", "Where the target length comes from", |ui| {
        let choices = TARGET_CHOICES.map(|(t, name, tip)| (Some(t), name, tip));
        if let Some(c) = rows::segmented(ui, ui.available_width(), shown, &choices) {
            chosen = c;
            picked = true;
        }
    });
    if picked && let Some(c) = chosen && t.target_from != Some(c) {
        t.target_from = Some(c);
        *t.preview.borrow_mut() = None;
    }
    let source = shown_source(t);
    let resolved = t.start.as_ref().map(|s| (s.target, s.source.clone()));
    let mut field = match source {
        TargetFrom::Manual => t.target.clone(),
        _ => resolved.as_ref().map(|(l, _)| super::panels::len_text(*l, true)).unwrap_or_default(),
    };
    let (hint, tip) = match source {
        TargetFrom::Manual => ("Type a length, e.g. 25mm", "The length to reach. Manual wins even when a rule covers the net"),
        _ => ("From the chosen source", "The length the chosen source gives. Type here to switch to Manual"),
    };
    if tool_rows::length_focus(ui, "Target", tip, &mut field, hint, mm, focus && source == TargetFrom::Manual) {
        t.target = field;
        if t.target_from != Some(TargetFrom::Manual) {
            t.target_from = Some(TargetFrom::Manual);
            *t.preview.borrow_mut() = None;
        }
    }
    let source = shown_source(t);
    let mut selected = shown_net(t);
    if source == TargetFrom::Net {
        let exclude: Vec<NetId> = t.start.as_ref().map(|s| {
            let mut v = vec![s.net];
            if t.mode == Mode::Pair && let Some((_, other)) = &s.pair {
                v.push(*other);
            }
            v
        }).unwrap_or_default();
        let nets = target_nets(b, &exclude, t.mode == Mode::Pair);
        if let Some(n) = pick_net(ui, "Target net", "The net whose routed length is the target", selected.as_deref(), &nets) {
            t.match_to = n.clone();
            selected = Some(n);
            if t.target_from != Some(TargetFrom::Net) {
                t.target_from = Some(TargetFrom::Net);
            }
            *t.preview.borrow_mut() = None;
        }
    }
    match source {
        TargetFrom::Manual => match manual_error(&t.target) {
            Some(why) => rows::note(ui, &why),
            None => rows::note(ui, "Manual wins over any rule. Type a length such as 25mm or 1000mil."),
        },
        TargetFrom::Rules => match &resolved {
            Some((_, src)) => rows::note(ui, &format!("Target from {src}. Type a length to use Manual.")),
            None => rows::note(ui, "The target comes from the MatchedLengths rule that covers the net. Click a track under a rule, or type a length to use Manual."),
        },
        TargetFrom::Net => match selected {
            Some(n) => rows::note(ui, &format!("Target from net {n}. Type a length to use Manual.")),
            None => rows::note(ui, "Pick the net whose routed length is the target. Type a length to use Manual."),
        },
    }
    if let Some(why) = &t.refused {
        rows::note(ui, why);
    }
}

fn pattern_nets(b: Option<&Board>, id: u64) -> Vec<NetId> {
    let Some(b) = b else { return vec![] };
    b.tuning(Id(id)).map(|t| t.lanes.iter().filter_map(|l| b.lane_on(l)?.0).collect()).unwrap_or_default()
}

fn rule_name(b: &Board, nets: &[NetId]) -> Option<String> {
    coppercraft_drc::length_groups(b).into_iter().find(|g| nets.iter().any(|n| g.net(*n).is_some())).map(|g| g.rule)
}

/// The net a placed pattern was last matched to in Properties. The board keeps only the length, so
/// this is what lets the panel go on naming the net.
pub(super) struct Matched {
    board: usize,
    id: u64,
    target: Option<Coord>,
    net: String,
}

impl Matched {
    pub(super) fn of(e: &Edit) -> Option<Self> {
        let net = e.match_to.clone().filter(|_| e.settings.target_from == TargetFrom::Net)?;
        Some(Self { board: e.board, id: e.id, target: e.settings.target, net })
    }

    /// The net's name, while pattern `id` still has the target it gave.
    pub(super) fn name_for(&self, board: usize, id: u64, now: &TuningSettings) -> Option<String> {
        ((self.board, self.id, self.target, TargetFrom::Net) == (board, id, now.target, now.target_from)).then(|| self.net.clone())
    }
}

impl Edit {
    /// From net is chosen but the net is not yet: there is no target to change to so far.
    pub(super) fn waits_for_net(&self) -> bool {
        self.target_changed && self.settings.target_from == TargetFrom::Net && self.match_to.is_none()
    }

    /// Leaves the target as `was` had it when no net was picked for it.
    pub(super) fn drop_unfinished_target(&mut self, was: &TuningSettings) {
        if self.waits_for_net() {
            (self.settings.target, self.settings.target_from, self.settings.clip) = (was.target, was.target_from, was.clip);
            self.target_changed = false;
        }
    }

    /// Choose where the picked pattern's target comes from.
    pub(super) fn set_target_from(&mut self, from: TargetFrom) {
        self.settings.target_from = from;
        self.settings.clip = true;
        self.target_changed = true;
        if from != TargetFrom::Net {
            self.match_to = None;
        }
    }

    /// Match the picked pattern to another net's routed length.
    pub(super) fn set_match_to(&mut self, net: Option<String>, b: Option<&Board>) {
        self.settings.target_from = TargetFrom::Net;
        self.settings.clip = true;
        self.target_changed = true;
        self.settings.target = net.as_deref().zip(b).and_then(|(n, b)| b.net(n).map(|id| coppercraft_drc::net_length(b, id)));
        self.match_to = net;
    }
}

/// Properties for a picked pattern's target: where it comes from, its length and the matched net.
pub(super) fn edit_controls(ui: &mut Ui, e: &mut Edit, target_now: Option<Coord>, b: Option<&Board>, allow_source: bool, mm: bool) {
    let nets = pattern_nets(b, e.id);
    if allow_source {
        let source = e.settings.target_from;
        let mut chosen = source;
        rows::row(ui, "Target from", "Where the target length comes from", |ui| {
            if let Some(c) = rows::segmented(ui, ui.available_width(), source, &TARGET_CHOICES) {
                chosen = c;
            }
        });
        if chosen != source {
            e.set_target_from(chosen);
        }
    }
    let source = e.settings.target_from;
    let mut field = match source {
        TargetFrom::Manual => e.settings.target.map(|x| super::panels::len_text(x, true)).unwrap_or_default(),
        _ => target_now.map(|x| super::panels::len_text(x, true)).unwrap_or_default(),
    };
    let (hint, tip) = match source {
        TargetFrom::Manual => ("Type a length, e.g. 25mm", "The length to reach. Manual wins even when a rule covers the net"),
        _ => ("From the chosen source", "The length the chosen source gives. Type here to switch to Manual"),
    };
    if tool_rows::length(ui, "Target", tip, &mut field, hint, mm) {
        let parsed = super::tools::len(&field).filter(|x| *x >= 0);
        e.settings.target = parsed;
        e.settings.target_from = TargetFrom::Manual;
        e.settings.clip = true;
        e.target_changed = true;
    }
    let source = e.settings.target_from;
    let mut selected = e.match_to.clone();
    if allow_source && source == TargetFrom::Net {
        let choices = target_nets(b, &nets, nets.len() > 1);
        if let Some(n) = pick_net(ui, "Target net", "The net whose routed length is the target", selected.as_deref(), &choices) {
            e.set_match_to(Some(n.clone()), b);
            selected = Some(n);
        }
    }
    match source {
        TargetFrom::Manual => {
            if e.settings.target.is_none_or(|x| x < 0) {
                rows::note(ui, "Type a Target length, for example 25mm or 1000mil.");
            } else {
                rows::note(ui, "Manual wins over any rule. Type a length such as 25mm or 1000mil.");
            }
        }
        TargetFrom::Rules => {
            let rule = b.and_then(|b| rule_name(b, &nets));
            match rule {
                Some(rule) => rows::note(ui, &format!("Target from MatchedLengths {rule}. Type a length to use Manual.")),
                None => rows::note(ui, "No MatchedLengths rule covers this pattern: choose Manual or From net, or add one in Design > Rules."),
            }
        }
        TargetFrom::Net => match selected {
            Some(n) => rows::note(ui, &format!("Target from net {n}. Type a length to use Manual.")),
            None if e.waits_for_net() => rows::note(ui, "Choose the net whose routed length is the target."),
            None => rows::note(ui, "The target is the routed length another net had. Choose a net to take its length now."),
        },
    }
}

#[cfg(test)]
#[path = "tune_target_tests.rs"]
mod tests;
