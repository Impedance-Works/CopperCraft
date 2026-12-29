//! What pads say for themselves, after a save. The import makes pad classes of it, each with a rule,
//! and names and numbers them anew at each read. So when a part goes or has another name, others stand
//! for the same: what each pad has is compared, and not what its class is called.

use super::compare::Report;
use super::told;
use coppercraft_model::pcb::{Board, Kind, PadClass, Rule};
use std::collections::{BTreeMap, BTreeSet};

/// What a rule says, without what is given anew at each read.
fn says(r: &Rule, but: &[&str]) -> Vec<(String, String)> {
    r.props().iter().filter(|(k, _)| !but.contains(&k.as_str())).cloned().collect()
}

/// The class that a rule made of what pads say is for.
fn class_of<'a>(r: &Rule, classes: &'a [PadClass]) -> Option<&'a PadClass> {
    classes.iter().find(|c| c.name == r.name() && r.scope1() == format!("InPadClass('{}')", c.name))
}

/// What the rules say of each of `pads`, by the classes it is in.
fn of_pads(pads: &BTreeSet<String>, classes: &[PadClass], rules: &[Rule]) -> BTreeMap<String, Vec<Vec<(String, String)>>> {
    let mut out: BTreeMap<String, Vec<_>> = BTreeMap::new();
    for r in rules {
        for pad in class_of(r, classes).iter().flat_map(|c| &c.pads).filter(|p| pads.contains(*p)) {
            out.entry(pad.clone()).or_default().push(says(r, &["NAME", "UNIQUEID", "PRIORITY", "SCOPE1EXPRESSION"]));
        }
    }
    out
}

/// Name what differs in the pad classes and their rules of a board: as it was read, as it is, and in the file.
pub(super) fn classes_and_rules(was: &Board, now: &Board, again: &Board, r: &mut Report) {
    let made = |c: &PadClass| was.rules.iter().any(|r| class_of(r, std::slice::from_ref(c)).is_some());
    let made: BTreeSet<&str> = was.pad_classes.iter().filter(|c| made(c)).map(|c| &*c.name).collect();
    let others = |b: &Board| b.pad_classes.iter().filter(|c| !made.contains(&*c.name)).cloned().collect::<Vec<_>>();
    let left: Vec<PadClass> = again.pad_classes.iter().filter(|c| !again.rules.iter().any(|r| class_of(r, std::slice::from_ref(c)).is_some())).cloned().collect();
    let pads: BTreeSet<String> = now.components.iter().flat_map(|c| c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(format!("{}-{}", c.designator, p.name)) } else { None })).collect();
    // The members are looked at with the rules as they were read: rules that were changed are told of below.
    let ours = of_pads(&pads, &now.pad_classes, &was.rules);
    if others(now) != left || ours != of_pads(&pads, &again.pad_classes, &again.rules) {
        let mut followed = now.clone();
        followed.pad_classes.clone_from(&was.pad_classes);
        followed.follow_components(was);
        r.setting("board pad classes", others(was) != others(now) || of_pads(&pads, &followed.pad_classes, &was.rules) != ours);
    }
    // The other rules are looked at one by one.
    let own = |b: &Board| {
        let mut all: BTreeMap<String, Vec<_>> = BTreeMap::new();
        for r in b.rules.iter().filter(|r| is_own(r, &[was, now])) {
            all.entry(r.name().to_string()).or_default().push(says(r, &["UNIQUEID", "PRIORITY"]));
        }
        all.values_mut().for_each(|v| v.sort());
        all
    };
    let (a, b) = (own(was), own(now));
    for name in a.keys().chain(b.keys()).collect::<BTreeSet<_>>().into_iter().filter(|n| a.get(*n) != b.get(*n)) {
        r.say(told::PAD_RULE, format!("rule {name}"), "it is made of what the pads of parts say in the KiCad files, and they still say the same: change those pads in KiCad too");
    }
}

/// Whether the rule is one made of what pads say, on one of these boards.
pub(super) fn is_own(r: &Rule, on: &[&Board]) -> bool {
    on.iter().any(|b| class_of(r, &b.pad_classes).is_some())
}
