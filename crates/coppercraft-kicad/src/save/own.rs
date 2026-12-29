//! What pads say for themselves, after a save. The import makes pad classes of it, each with a rule,
//! and names and numbers them anew at each read. So when a part goes or has another name, others stand
//! for the same: what each pad has is compared, and not what its class is called. The nets of a net
//! class are those the file has, and one that nothing is on any more is not in it.

use super::compare::{Report, unlike};
use coppercraft_model::pcb::{Board, Kind, NetClass, PadClass, Rule};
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

/// Name what differs in the net classes of a board.
fn net_classes(was: &Board, now: &Board, again: &Board, r: &mut Report) {
    let nets: BTreeSet<&str> = again.nets.iter().map(|n| &*n.name).collect();
    let had = |c: &NetClass, n: &String| was.classes.iter().any(|w| w.name == c.name && w.nets.contains(n));
    let ours: Vec<NetClass> = now.classes.iter().map(|c| NetClass { name: c.name.clone(), nets: c.nets.iter().filter(|n| nets.contains(&***n) || !had(c, n)).cloned().collect() }).collect();
    if ours != again.classes {
        r.say("board classes", unlike(was.classes != now.classes));
    }
}

/// Name what differs in the classes and the rules of a board: as it was read, as it is, and in the file.
pub(super) fn classes_and_rules(was: &Board, now: &Board, again: &Board, r: &mut Report) {
    net_classes(was, now, again, r);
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
        r.say("board pad classes", unlike(others(was) != others(now) || of_pads(&pads, &followed.pad_classes, &was.rules) != ours));
    }
    // The others by their order: their numbers move up when one made of what pads say goes.
    let plain = |b: &Board| b.rules.iter().filter(|r| class_of(r, &b.pad_classes).is_none()).map(|r| says(r, &["UNIQUEID", "PRIORITY"])).collect::<Vec<_>>();
    let changed = was.rules != now.rules;
    if changed && now.rules != again.rules || !changed && plain(was) != plain(again) {
        r.say("board rules", unlike(changed));
    }
}
