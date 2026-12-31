//! The Review Changes as data. `pcb.update_from_schematic` and `sch.update_from_pcb`
//! list what they change (`preview`) and take a list of changes to leave out (`leave_out`), for
//! the Review Changes window, scripts and agents alike. A change that cannot be made without one
//! that is left out (a pad's net without its part) is left out with it.

mod forward;
mod record;
#[cfg(test)]
mod tests;

pub(super) use forward::{describe, settle};
pub(super) use record::{Of, command};
pub use record::{heading, kinds};
use crate::{Error, Result, Session};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// What to do about a sheet the project was opened without.
pub(super) const PUT_BACK: &str = "put the file back beside the project (from git or a backup) and open the project again (project.open), or, if the sheet is not wanted any more, take its line out of the .ccprj file and open it again";

/// The warning for sheets whose files were missing when the project was opened: none when every sheet is open.
pub(super) fn missing_sheets(s: &Session) -> Option<String> {
    let absent = s.sheets_not_opened();
    (!absent.is_empty()).then(|| format!("this project was opened without {}, whose file was missing, so its parts and connections are left out here: {PUT_BACK}", absent.join(", ")))
}

/// What a change does, in the order the change order lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    RemoveComponent,
    AddComponent,
    ChangeDesignator,
    ChangeComment,
    ChangeParameter,
    ChangeFootprint,
    SwapPins,
    AddNet,
    ChangePadNet,
    RemoveNet,
    RemoveDifferentialPair,
    AddDifferentialPair,
    AddNetClass,
    RemoveNetClassMember,
    AddNetClassMember,
    AddImpedanceProfile,
    AddRule,
    ChangeRule,
}

impl Kind {
    /// The group's heading.
    pub fn title(self) -> &'static str {
        match self {
            Self::RemoveComponent => "Remove Components",
            Self::AddComponent => "Add Components",
            Self::ChangeDesignator => "Change Component Designators",
            Self::ChangeComment => "Change Component Comments",
            Self::ChangeParameter => "Change Component Parameters",
            Self::ChangeFootprint => "Change Footprints",
            Self::SwapPins => "Swap Pins",
            Self::AddNet => "Add Nets",
            Self::ChangePadNet => "Change Pad Nets",
            Self::RemoveNet => "Remove Nets",
            Self::RemoveDifferentialPair => "Remove Differential Pairs",
            Self::AddDifferentialPair => "Add Differential Pairs",
            Self::AddNetClass => "Add Net Classes",
            Self::RemoveNetClassMember => "Remove Net Class Members",
            Self::AddNetClassMember => "Add Net Class Members",
            Self::AddImpedanceProfile => "Add Impedance Profiles",
            Self::AddRule => "Add Rules",
            Self::ChangeRule => "Change Rules",
        }
    }

    /// The name in a change's id, and what `leave_out` takes for all of its kind.
    pub fn name(self) -> String {
        json!(self).as_str().unwrap_or_default().to_string()
    }

    fn id(self, key: &str) -> String {
        format!("{}:{key}", self.name())
    }
}

/// One change, which `leave_out` can leave out by its `id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// The kind and what it changes: `add_component:R7`, `change_pad_net:U1.3`.
    pub id: String,
    pub kind: Kind,
    /// The part, pad, net, class or rule changed.
    pub object: String,
    /// What was there, and what comes in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The changes this one cannot be made without.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// Why it cannot be made, or should not be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

impl Change {
    pub(super) fn new(kind: Kind, object: impl Into<String>, from: Option<String>, to: Option<String>) -> Self {
        let object = object.into();
        Self { id: kind.id(&object), kind, object, from, to, needs: vec![], problem: None }
    }
}

/// `left`, and every change that cannot be made without one of them.
fn with_dependents(changes: &[Change], left: impl IntoIterator<Item = String>) -> HashSet<String> {
    let mut on: HashMap<&str, Vec<&str>> = HashMap::new();
    for c in changes {
        for n in &c.needs { on.entry(n).or_default().push(&c.id) }
    }
    let mut todo: Vec<String> = left.into_iter().collect();
    let mut out = HashSet::new();
    while let Some(id) = todo.pop() {
        if out.contains(&id) { continue }
        todo.extend(on.get(id.as_str()).into_iter().flatten().map(|d| d.to_string()));
        out.insert(id);
    }
    out
}

/// The options both update commands take.
#[derive(Deserialize)]
pub(super) struct Options {
    #[serde(default)]
    preview: bool,
    leave_out: Option<Vec<String>>,
}

/// Which changes an update may make. The default is all of them, with nothing listed.
#[derive(Default)]
pub(super) struct Gate {
    /// Only making the list: a change that cannot be made is noted, and the rest goes on.
    listing: bool,
    /// The only changes that may be made, and the ones left out.
    only: Option<HashSet<String>>,
    left: HashSet<String>,
    /// Changes that cannot be made, with the reason: kind, object, what it would give.
    problems: Vec<(Kind, String, Option<String>, String)>,
    /// What the update did, for the list.
    pub changes: Vec<Change>,
}

impl Gate {
    pub fn listing(&self) -> bool {
        self.listing
    }

    pub fn may(&self, kind: Kind, key: &str) -> bool {
        self.only.as_ref().is_none_or(|o| o.contains(&kind.id(key)))
    }

    /// Whether it was left out: `leave_out` named it, or something it needs.
    pub fn left(&self, kind: Kind, key: &str) -> bool {
        self.left.contains(&kind.id(key))
    }

    /// A change that cannot be made stops the update, unless this only makes the list.
    pub fn fail(&mut self, kind: Kind, object: &str, to: Option<String>, e: Error) -> Result<()> {
        if !self.listing { return Err(e) }
        self.problem(kind, object, to, e.to_string());
        Ok(())
    }

    pub fn problem(&mut self, kind: Kind, object: &str, to: Option<String>, why: String) {
        if self.listing { self.problems.push((kind, object.into(), to, why)) }
    }

    /// Put the problems on their changes; one that was not made at all gets its line here.
    fn note_problems(&mut self) {
        for (kind, object, to, why) in std::mem::take(&mut self.problems) {
            let id = kind.id(&object);
            let k = self.changes.iter().position(|c| c.id == id).unwrap_or_else(|| {
                self.changes.push(Change::new(kind, object, None, to));
                self.changes.len() - 1
            });
            self.changes[k].problem.get_or_insert(why);
        }
    }
}

/// The ids `leave_out` names: a change's id, or a kind for all of that kind.
fn resolve(changes: &[Change], leave_out: &[String]) -> Result<Vec<String>> {
    let mut out = vec![];
    for name in leave_out {
        let hit: Vec<String> = changes.iter().filter(|c| c.id == *name || c.kind.name() == *name).map(|c| c.id.clone()).collect();
        // A kind with nothing to change now is no mistake.
        if hit.is_empty() && serde_json::from_value::<Kind>(json!(name)).is_err() {
            return Err(Error::Refused(format!("leave_out: `{name}` is not one of the changes; run this with {{\"preview\": true}} and take the `id` of a change from `changes`, or its `kind` for all of that kind")));
        }
        out.extend(hit);
    }
    Ok(out)
}

/// The order changes are listed in: by kind, then by object.
fn sort(changes: &mut [Change]) {
    changes.sort_by_cached_key(|c| (c.kind, sort_key(&c.object), c.id.clone()));
}

/// Run `update` as `options` ask: all of it, only for the list, or without the changes left out.
/// What it made is kept as a change order of `of`.
pub(super) fn run(s: &mut Session, options: &Options, of: Of, mut update: impl FnMut(&mut Session, &mut Gate) -> Result<Value>) -> Result<Value> {
    // The parts of a sheet that is not open would look deleted.
    let absent = s.sheets_not_opened();
    if !absent.is_empty() {
        return Err(Error::Refused(format!("this project was opened without {}, whose file was missing, so its parts cannot be compared with the board: {PUT_BACK}", absent.join(", "))));
    }
    if !options.preview && options.leave_out.is_none() {
        let mut gate = Gate::default();
        let mut out = update(s, &mut gate)?;
        sort(&mut gate.changes);
        record::record(s, of, &gate.changes, vec![], &mut out);
        return Ok(out);
    }
    let before = s.project.clone();
    let mut gate = Gate { listing: true, ..Gate::default() };
    let mut out = update(s, &mut gate)?;
    gate.note_problems();
    let mut changes = gate.changes;
    sort(&mut changes);
    let mut left_out = vec![];
    if let Some(leave_out) = &options.leave_out {
        let left = with_dependents(&changes, resolve(&changes, leave_out)?);
        let only = changes.iter().map(|c| c.id.clone()).filter(|id| !left.contains(id)).collect();
        s.project = before.clone();
        let mut gate = Gate { only: Some(only), left, ..Gate::default() };
        out = update(s, &mut gate)?;
        let made: HashSet<&str> = gate.changes.iter().map(|c| c.id.as_str()).collect();
        let (did, not): (Vec<Change>, Vec<Change>) = changes.into_iter().partition(|c| made.contains(c.id.as_str()));
        left_out = not.into_iter().map(|c| c.id).collect();
        out["left_out"] = json!(left_out);
        changes = did;
    }
    if options.preview {
        s.project = before;
        out["message"] = json!(match changes.len() {
            0 => "Preview: nothing to change".to_string(),
            1 => "Preview: 1 change, not made".to_string(),
            n => format!("Preview: {n} changes, not made"),
        });
    } else {
        record::record(s, of, &changes, left_out, &mut out);
    }
    out["changes"] = json!(changes);
    Ok(out)
}

/// R2 before R10, and U1.2 before U1.10.
fn sort_key(object: &str) -> ((String, u64, String), (String, u64, String)) {
    let key = coppercraft_model::designator_key;
    let (d, pad) = object.rsplit_once('.').unwrap_or((object, ""));
    (key(d), key(pad))
}
