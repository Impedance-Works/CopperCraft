//! `pcb.drc.waive`: accept a DRC violation with a reason. A waiver is kept with the board and holds
//! for one violation exactly as it was found: when the objects or the measured value change, the
//! violation comes back, so a waiver never hides a new problem.

use super::board_mut;
use super::drc_report::item_words;
use crate::{Command, Error, params};
use coppercraft_drc::Violation;
use coppercraft_model::layer_name::shown_in;
use coppercraft_model::pcb::{Board, BoardOptions, DrcWaiver};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_DRC_WAIVE, &PCB_DRC_UNWAIVE]
}

/// What DRC found, with the waived violations set apart.
#[derive(Default)]
pub(crate) struct Found {
    pub open: Vec<Violation>,
    /// Each waived violation and the reason given.
    pub waived: Vec<(Violation, String)>,
    /// Waivers that matched nothing: their violation is fixed or has changed.
    pub lapsed: Vec<DrcWaiver>,
    /// The parts with a height and no 3D body, judged by the box round their footprint.
    pub by_box: Vec<String>,
}

fn kind_text(v: &Violation) -> String {
    json!(v.kind).as_str().unwrap_or_default().to_string()
}

fn sorted(mut items: Vec<String>) -> Vec<String> {
    items.sort();
    items
}

pub(crate) fn split(b: &Board, found: Vec<Violation>) -> Found {
    let waivers = b.options.as_ref().map(|o| o.waivers.as_slice()).unwrap_or_default();
    if waivers.is_empty() {
        return Found { open: found, ..Default::default() };
    }
    // By the message in today's words: one saved before a layer's shown name changed still holds.
    let mut by_message: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, w) in waivers.iter().enumerate() {
        by_message.entry(shown_in(&w.message)).or_default().push(i);
    }
    let mut used = vec![false; waivers.len()];
    let mut out = Found::default();
    for v in found {
        let hit = by_message.get(&shown_in(&v.message)).and_then(|list| {
            let items = sorted(v.items.iter().map(|i| i.to_string()).collect());
            list.iter().copied().find(|&i| waivers[i].kind == kind_text(&v) && waivers[i].items == items)
        });
        match hit {
            Some(i) => {
                used[i] = true;
                out.waived.push((v, waivers[i].reason.clone()));
            }
            None => out.open.push(v),
        }
    }
    out.lapsed = waivers.iter().zip(used).filter(|(_, used)| !used).map(|(w, _)| w.clone()).collect();
    out
}

/// The part of a `pcb.drc` violation a waiver is matched by; whatever else it carries is ignored.
#[derive(Deserialize)]
struct Named {
    kind: String,
    #[serde(default)]
    items: Vec<Value>,
    message: String,
    /// The rest of what pcb.drc says of a violation, so that one can be passed back as it came.
    #[serde(default, rename = "at")]
    _at: Option<IgnoredAny>,
    #[serde(default, rename = "area")]
    _area: Option<IgnoredAny>,
    #[serde(default, rename = "objects")]
    _objects: Option<IgnoredAny>,
    #[serde(default, rename = "severity")]
    _severity: Option<IgnoredAny>,
    #[serde(default, rename = "reason")]
    _reason: Option<IgnoredAny>,
}

/// One violation, or a list of them, in `violation`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Many {
    One(Named),
    List(Vec<Named>),
}

impl Named {
    /// Items as pcb.drc writes them, or in words ("R1.2", "item 17") as `lapsed_waivers` lists them.
    fn waiver(self, reason: String) -> DrcWaiver {
        let items = self.items.iter().filter_map(|i| i.as_str().map(str::to_string).or_else(|| item_words(i))).collect();
        DrcWaiver { kind: self.kind, items: sorted(items), message: self.message, reason }
    }

    /// What it is, for refusing one in a list: its kind and message.
    fn label(&self) -> String {
        if self.message.is_empty() { format!("kind `{}`", self.kind) } else { format!("kind `{}`, message \"{}\"", self.kind, self.message) }
    }

    /// Kind, items and message, as pcb.drc finds them.
    fn key(&self) -> (String, Vec<String>, String) {
        let items = self.items.iter().filter_map(|i| i.as_str().map(str::to_string).or_else(|| item_words(i))).collect();
        (self.kind.clone(), sorted(items), shown_in(&self.message))
    }
}

/// The violations in `violation` (one or a list) and `violations` (a list); None when neither is given.
fn listed(one: Option<Many>, many: Option<Vec<Named>>) -> Option<Vec<Named>> {
    if one.is_none() && many.is_none() {
        return None;
    }
    let mut out = vec![];
    match one {
        Some(Many::One(v)) => out.push(v),
        Some(Many::List(v)) => out.extend(v),
        None => {}
    }
    if let Some(v) = many {
        out.extend(v);
    }
    Some(out)
}

/// Which violation is meant, in the words of a refusal.
fn who(i: usize, n: usize, v: &Named) -> String {
    if n > 1 { format!("violation {} ({})", i + 1, v.label()) } else { format!("that violation ({})", v.label()) }
}

fn same(a: &DrcWaiver, b: &DrcWaiver) -> bool {
    a.kind == b.kind && a.items == b.items && shown_in(&a.message) == shown_in(&b.message)
}

cmd!(PCB_DRC_WAIVE, "pcb.drc.waive", "Waive Violation", "Accept one design rule violation, or a list of them, with the reason. Pass each as pcb.drc returned it (its `kind`, `items` and `message`), either one or a list in `violation`, or a list in `violations`. pcb.drc then lists them under `waived` with the reason and no longer counts them. All of a list are waived in one undo step; if one is not a violation pcb.drc found, or cannot be waived, nothing changes and the refusal says which. The waiver is saved with the board and holds only for this violation as it was measured: if the objects or the distance change, the violation is reported again. Fix the board or the rule when you can; waive only what the board's fab or datasheet allows.", edits: true,
    example: json!({"board": 0, "violation": {"kind": "clearance", "items": [{"pad": {"designator": "R1", "pad": "2"}}, {"item": 17}], "message": "Clearance (Clearance) 0.15mm: Pad R1-2 and item 17 are 0.140 mm apart"}, "reason": "Same net tie, checked with the fab"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, violation: Option<Many>, violations: Option<Vec<Named>>, #[serde(default)] reason: String }
        let a: A = params("pcb.drc.waive", v)?;
        let Some(ns) = listed(a.violation, a.violations).filter(|v| !v.is_empty()) else {
            return Err(Error::Refused("a waiver needs a violation: pass `violation` (one from pcb.drc, or a list) or `violations` (a list), unchanged from pcb.drc".into()));
        };
        let reason = a.reason.trim();
        if reason.is_empty() {
            return Err(Error::Refused("a waiver needs a reason: say in `reason` why this violation is acceptable".into()));
        }
        let n = ns.len();
        for (i, v) in ns.iter().enumerate() {
            let at = who(i, n, v);
            if v.kind == "pour_blocked" {
                return Err(Error::Refused(format!("{at}: a pour that can never fill cannot be waived: move it up in the pour order (pcb.pour.unblock) or remove it, then run pcb.drc again")));
            }
            if v.kind == "pour_out_of_date" {
                return Err(Error::Refused(format!("{at}: a pour that is out of date cannot be waived: repour it (pcb.pour.repour), then run pcb.drc again")));
            }
            if v.kind.is_empty() || v.message.is_empty() {
                return Err(Error::Refused(format!("{at}: the violation needs its `kind` and `message`: pass one from the `violations` pcb.drc returns, unchanged")));
            }
        }
        // Every one must be on the board's pcb.drc result: an old or made-up one would lapse at once.
        let known = super::design::known_violations(s, a.board)?;
        let have: HashSet<_> = known.iter().filter_map(|x| serde_json::from_value::<Named>(x.clone()).ok()).map(|v| v.key()).collect();
        for (i, v) in ns.iter().enumerate() {
            if !have.contains(&v.key()) {
                return Err(Error::Refused(format!("{} is not a violation pcb.drc found on board {}: pass one from its `violations` or `waived` list, unchanged", who(i, n, v), a.board)));
            }
        }
        let b = board_mut(s, a.board)?;
        let list = &mut b.options.get_or_insert_with(BoardOptions::default).waivers;
        let total = {
            for v in ns {
                let new = v.waiver(reason.to_string());
                match list.iter_mut().find(|w| same(w, &new)) {
                    Some(w) => w.reason = new.reason,
                    None => list.push(new),
                }
            }
            list.len()
        };
        Ok(json!({"waivers": total}))
    });

cmd!(PCB_DRC_UNWAIVE, "pcb.drc.unwaive", "Remove Waiver", "Take back a waiver made with pcb.drc.waive, so the violation is reported again. Pass one or a list of violations from the `waived` or `lapsed_waivers` list pcb.drc returns, in `violation` or `violations`; without it, every waiver of the board is removed. All of a list are lifted in one undo step; if one is not waived, nothing changes and the refusal says which.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, violation: Option<Many>, violations: Option<Vec<Named>> }
        let a: A = params("pcb.drc.unwaive", v)?;
        let wants = listed(a.violation, a.violations);
        let b = board_mut(s, a.board)?;
        let Some(list) = b.options.as_mut().map(|o| &mut o.waivers) else {
            return match wants {
                None => Ok(json!({"removed": 0})),
                Some(ns) => {
                    let label = ns.first().map_or_else(|| "that violation".to_string(), |v| format!("that violation ({})", v.label()));
                    Err(Error::Refused(format!("{label} is not waived: pass one from the `waived` or `lapsed_waivers` list of pcb.drc, unchanged")))
                }
            };
        };
        let Some(ns) = wants else {
            return Ok(json!({"removed": std::mem::take(list).len()}));
        };
        let n = ns.len();
        let labels: Vec<String> = ns.iter().enumerate().map(|(i, v)| who(i, n, v)).collect();
        let goes: Vec<DrcWaiver> = ns.into_iter().map(|v| v.waiver(String::new())).collect();
        let mut used = vec![false; list.len()];
        let mut chosen = vec![];
        for (i, gone) in goes.iter().enumerate() {
            let Some(pos) = list.iter().enumerate().position(|(j, w)| !used[j] && same(w, gone)) else {
                return Err(Error::Refused(format!("{} is not waived: pass one from the `waived` or `lapsed_waivers` list of pcb.drc, unchanged", labels[i])));
            };
            used[pos] = true;
            chosen.push(pos);
        }
        let before = list.len();
        chosen.sort_unstable();
        for pos in chosen.into_iter().rev() {
            list.remove(pos);
        }
        Ok(json!({"removed": before - list.len()}))
    });
