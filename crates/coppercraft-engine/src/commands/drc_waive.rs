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
use std::collections::HashMap;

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

/// How a waiver row names its objects, as the saved waiver and results have always named them:
/// a pad is "R1.2".
fn item_key(r: &coppercraft_drc::ItemRef) -> String {
    match r {
        coppercraft_drc::ItemRef::Pad { designator, pad } => format!("{designator}.{pad}"),
        _ => r.to_string(),
    }
}

fn value_key(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return Some(s.to_string());
    }
    if let Some(p) = v.get("pad") {
        return Some(format!("{}.{}", p["designator"].as_str().unwrap_or("?"), p["pad"].as_str().unwrap_or("?")));
    }
    item_words(v)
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
            let items = sorted(v.items.iter().map(item_key).collect());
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

impl Named {
    /// Items as pcb.drc writes them, or in words ("R1.2", "item 17") as `lapsed_waivers` lists them.
    fn waiver(self, reason: String) -> DrcWaiver {
        let items = self.items.iter().filter_map(value_key).collect();
        DrcWaiver { kind: self.kind, items: sorted(items), message: self.message, reason }
    }
}

fn same(a: &DrcWaiver, b: &DrcWaiver) -> bool {
    a.kind == b.kind && a.items == b.items && shown_in(&a.message) == shown_in(&b.message)
}

cmd!(PCB_DRC_WAIVE, "pcb.drc.waive", "Waive Violation", "Accept one design rule violation, with the reason. Pass `violation` as pcb.drc returned it (its `kind`, `items` and `message`). pcb.drc then lists it under `waived` with the reason and no longer counts it. The waiver is saved with the board and holds only for this violation as it was measured: if the objects or the distance change, the violation is reported again. Fix the board or the rule when you can; waive only what the board's fab or datasheet allows.", edits: true,
    example: json!({"board": 0, "violation": {"kind": "clearance", "items": [{"pad": {"designator": "R1", "pad": "2"}}, {"item": 17}], "message": "Clearance (Clearance) 0.15mm: Pad R1-2 and item 17 are 0.140 mm apart"}, "reason": "Same net tie, checked with the fab"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, violation: Named, #[serde(default)] reason: String }
        let a: A = params("pcb.drc.waive", v)?;
        let b = board_mut(s, a.board)?;
        let reason = a.reason.trim();
        if reason.is_empty() {
            return Err(Error::Refused("a waiver needs a reason: say in `reason` why this violation is acceptable".into()));
        }
        if a.violation.kind == "pour_blocked" {
            return Err(Error::Refused("a pour that can never fill cannot be waived: move it up in the pour order (pcb.pour.unblock) or remove it, then run pcb.drc again".into()));
        }
        if a.violation.kind == "pour_out_of_date" {
            return Err(Error::Refused("a pour that is out of date cannot be waived: repour it (pcb.pour.repour), then run pcb.drc again".into()));
        }
        if a.violation.kind.is_empty() || a.violation.message.is_empty() {
            return Err(Error::Refused("the violation needs its `kind` and `message`: pass one from the `violations` pcb.drc returns, unchanged".into()));
        }
        let new = a.violation.waiver(reason.to_string());
        let list = &mut b.options.get_or_insert_with(BoardOptions::default).waivers;
        match list.iter_mut().find(|w| same(w, &new)) {
            Some(w) => w.reason = new.reason,
            None => list.push(new),
        }
        Ok(json!({"waivers": list.len()}))
    });

cmd!(PCB_DRC_UNWAIVE, "pcb.drc.unwaive", "Remove Waiver", "Take back a waiver made with pcb.drc.waive, so the violation is reported again. Pass `violation` from the `waived` or `lapsed_waivers` list pcb.drc returns; without it, every waiver of the board is removed.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, violation: Option<Named> }
        let a: A = params("pcb.drc.unwaive", v)?;
        let b = board_mut(s, a.board)?;
        let Some(list) = b.options.as_mut().map(|o| &mut o.waivers) else {
            return if a.violation.is_none() { Ok(json!({"removed": 0})) } else { Err(no_waiver()) };
        };
        let before = list.len();
        match a.violation.map(|v| v.waiver(String::new())) {
            Some(gone) => list.retain(|w| !same(w, &gone)),
            None => return Ok(json!({"removed": std::mem::take(list).len()})),
        }
        if list.len() == before {
            return Err(no_waiver());
        }
        Ok(json!({"removed": before - list.len()}))
    });

fn no_waiver() -> Error {
    Error::Refused("that violation is not waived: pass one from the `waived` or `lapsed_waivers` list of pcb.drc, unchanged".into())
}
