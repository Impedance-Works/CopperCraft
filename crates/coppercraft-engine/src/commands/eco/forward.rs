//! What Update PCB changed on a board, found by comparing it with the board before, and the
//! left-out changes that are easier taken back than never made.

use super::{Change, Gate, Kind};
use coppercraft_model::pcb::{self, Board, Rule};
use coppercraft_model::rules::query::nets_named;
use coppercraft_model::{Id, Param};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};

/// After an update: take back what was left out, put the parts in their old order, and list what
/// is different from `old`. `drawn` are the schematic's nets, `out` is the update's answer.
pub(in crate::commands) fn settle(old: &Board, b: &mut Board, drawn: &HashSet<String>, out: &mut Value, gate: &mut Gate) {
    let followed = followed(out);
    // The names this update gives: a change's id has the new name, also when the part keeps its old one.
    let names: HashMap<Id, String> = b.components.iter().map(|c| (c.id, c.designator.clone())).collect();
    if gate.only.is_some() {
        take_back(old, b, gate);
        let place: HashMap<Id, usize> = old.components.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        b.components.sort_by_key(|c| place.get(&c.id).copied().unwrap_or(usize::MAX));
    }
    drop_nets(b, drawn, out, gate);
    gate.changes = list(old, b, &followed, &names);
    if gate.only.is_some() {
        correct(out, gate);
    }
}

/// Take the nets off the board that the schematic does not have (`drawn` are those it has) and
/// nothing uses any more, such as the old name of a renamed net. With no schematic they all stay.
fn drop_nets(b: &mut Board, drawn: &HashSet<String>, out: &mut Value, gate: &Gate) {
    if drawn.is_empty() { return }
    let gone: BTreeSet<String> = b.idle_nets().into_iter().filter(|n| !drawn.contains(*n) && gate.may(Kind::RemoveNet, n)).map(String::from).collect();
    if gone.is_empty() { return }
    b.remove_nets(&gone);
    out["nets_removed"] = json!(gone);
}

/// Old net, new net, and the classes, pairs and rules that took the new name.
type Followed = Vec<(String, String, Vec<String>)>;

fn followed(out: &Value) -> Followed {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    out["constraints_renamed"].as_array().into_iter().flatten().map(|r| (text(&r["from"]), text(&r["to"]), r["in"].as_array().into_iter().flatten().map(text).collect())).collect()
}

/// The answer says what was done, not what was taken back again.
fn correct(out: &mut Value, gate: &Gate) {
    let made = |k: Kind| gate.changes.iter().filter(|c| c.kind == k).count();
    out["params_changed"] = json!(made(Kind::ChangeComment) + made(Kind::ChangeParameter));
    if let Some(renamed) = out["renamed"].as_array_mut() {
        renamed.retain(|r| gate.may(Kind::ChangeDesignator, r["from"].as_str().unwrap_or_default()));
    }
    for r in out["constraints_renamed"].as_array_mut().into_iter().flatten() {
        let to = r["to"].as_str().unwrap_or_default().to_string();
        if let Some(on) = r["in"].as_array_mut() {
            on.retain(|on| {
                let on = on.as_str().unwrap_or_default();
                let is = |head: &str| on.strip_prefix(head);
                if let Some(c) = is("class ") { gate.may(Kind::AddNetClassMember, &format!("{c}/{to}")) }
                else if let Some(p) = is("differential pair ") { gate.may(Kind::AddDifferentialPair, p) }
                else { is("rule ").is_none_or(|r| gate.may(Kind::ChangeRule, r)) }
            });
        }
    }
    let empty = |r: &Value| r["in"].as_array().is_some_and(Vec::is_empty);
    if let Some(all) = out["constraints_renamed"].as_array_mut() { all.retain(|r| !empty(r)) }
    if let Some(o) = out.as_object_mut() {
        o.retain(|k, v| !matches!(k.as_str(), "renamed" | "constraints_renamed") || v.as_array().is_some_and(|a| !a.is_empty()));
    }
}

/// Value and footprint: "100n, 0402".
pub(in crate::commands) fn describe(params: &[Param], footprint: &str) -> Option<String> {
    let value = ["Value", "Comment"].iter().find_map(|n| coppercraft_model::param(params, n).filter(|v| !v.is_empty()));
    let all: Vec<&str> = value.into_iter().chain((!footprint.is_empty()).then_some(footprint)).collect();
    (!all.is_empty()).then(|| all.join(", "))
}

fn param_key(designator: &str, name: &str) -> (Kind, String) {
    let comment = ["Value", "Comment"].iter().any(|n| name.eq_ignore_ascii_case(n));
    (if comment { Kind::ChangeComment } else { Kind::ChangeParameter }, format!("{designator}.{name}"))
}

/// The parameters that differ: name, old value, new value.
fn param_changes<'a>(old: &'a [Param], new: &'a [Param]) -> Vec<(&'a str, Option<&'a str>, Option<&'a str>)> {
    let get = coppercraft_model::param;
    let gone = old.iter().filter(|p| get(new, &p.name).is_none()).map(|p| (p.name.as_str(), Some(p.value.as_str()), None));
    new.iter().map(|p| (p.name.as_str(), get(old, &p.name), Some(p.value.as_str()))).filter(|(_, was, now)| was != now).chain(gone).collect()
}

/// A footprint without its nets and its part's name, which are listed on their own.
fn shape(c: &pcb::Component) -> pcb::Footprint {
    let mut f = c.footprint.clone();
    for item in &mut f.items {
        item.net = None;
        match &mut item.kind {
            pcb::Kind::Pad(p) => p.net = None,
            pcb::Kind::Text(t) if t.text == c.designator => t.text.clear(),
            _ => {}
        }
    }
    f
}

/// Each numbered pad once, with its net.
fn pads<'a>(b: &'a Board, c: &'a pcb::Component) -> Vec<(&'a str, Option<&'a str>)> {
    let mut seen = HashSet::new();
    c.footprint.items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) => seen.insert(p.name.as_str()).then(|| (p.name.as_str(), p.net.or(i.net).and_then(|n| b.net_name(n)))),
        _ => None,
    }).collect()
}

/// Whether two rules differ in more than their place among the others, which a new rule moves.
fn rule_differs(old: &Rule, new: &Rule) -> bool {
    if old.priority() == new.priority() { return old != new }
    let mut same = new.clone();
    same.set_priority(old.priority());
    same != *old
}

fn profile<'a>(b: &'a Board, r: &'a Rule) -> Option<String> {
    let name = r.get("IMPEDANCEPROFILE").filter(|n| !n.is_empty())?;
    Some(b.impedance.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map_or(name.to_string(), |p| format!("{} Ω", p.target)))
}

fn new_rule(b: &Board, r: &Rule) -> String {
    let kind = match r.kind() {
        pcb::RuleKind::DiffPairsRouting => "Differential pair".to_string(),
        k => k.name().to_string(),
    };
    [Some(kind), profile(b, r)].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// What a changed rule says before and after, only where the two differ.
fn rule_texts(old: &Board, o: &Rule, b: &Board, r: &Rule) -> (String, String) {
    let (a, c) = ([o.scope1().to_string(), o.scope2().to_string(), profile(old, o).unwrap_or_default()], [r.scope1().to_string(), r.scope2().to_string(), profile(b, r).unwrap_or_default()]);
    let shown = |of: &[String; 3]| {
        let v: Vec<&str> = (0..3).filter(|&i| a[i] != c[i]).map(|i| if of[i].is_empty() { "(none)" } else { of[i].as_str() }).collect();
        if v.is_empty() { "settings".to_string() } else { v.join(", ") }
    };
    (shown(&a), shown(&c))
}

fn pair_text(p: &pcb::DiffPair) -> String {
    format!("{} / {}", p.positive, p.negative)
}

/// Every change from `old` to `b`, with what each needs.
fn list(old: &Board, b: &Board, followed: &Followed, names: &HashMap<Id, String>) -> Vec<Change> {
    let some = |t: &str| Some(t.to_string());
    let mut out = vec![];
    let was: HashMap<Id, &pcb::Component> = old.components.iter().map(|c| (c.id, &**c)).collect();
    let here: HashSet<Id> = b.components.iter().map(|c| c.id).collect();
    for c in old.components.iter().filter(|c| !here.contains(&c.id)) {
        out.push(Change::new(Kind::RemoveComponent, &c.designator, describe(&c.params, &c.footprint.name), None));
    }
    let mut on_net: HashMap<&str, Vec<String>> = HashMap::new();
    for c in &b.components {
        let d = &names[&c.id];
        let o = was.get(&c.id).copied();
        let before: HashMap<&str, Option<&str>> = o.map(|o| pads(old, o).into_iter().collect()).unwrap_or_default();
        let mut swapped = false;
        if let Some(o) = o {
            if o.designator != c.designator {
                out.push(Change::new(Kind::ChangeDesignator, &o.designator, some(&o.designator), some(d)));
            }
            for (name, from, to) in param_changes(&o.params, &c.params) {
                let (kind, key) = param_key(d, name);
                let mut change = Change::new(kind, key, from.map(String::from), to.map(String::from));
                if kind == Kind::ChangeComment { change.object.clone_from(d) }
                out.push(change);
            }
            swapped = shape(o) != shape(c);
            if swapped {
                let (from, to) = (&o.footprint.name, &c.footprint.name);
                let to = if from == to { format!("{to} with other pads or artwork") } else { to.clone() };
                out.push(Change::new(Kind::ChangeFootprint, d, some(from), Some(to)));
            }
        } else {
            out.push(Change::new(Kind::AddComponent, d, None, describe(&c.params, &c.footprint.name)));
        }
        for (pad, net) in pads(b, c) {
            let object = format!("{d}.{pad}");
            if let Some(n) = net { on_net.entry(n).or_default().push(object.clone()) }
            let from = before.get(pad).copied().flatten();
            if from == net { continue }
            let mut change = Change::new(Kind::ChangePadNet, object, some(from.unwrap_or("No Net")), some(net.unwrap_or("No Net")));
            if o.is_none() { change.needs.push(Kind::AddComponent.id(d)) }
            if swapped && !before.contains_key(pad) { change.needs.push(Kind::ChangeFootprint.id(d)) }
            out.push(change);
        }
    }
    let had: HashSet<&str> = old.nets.iter().map(|n| n.name.as_str()).collect();
    for n in b.nets.iter().filter(|n| !had.contains(n.name.as_str())) {
        out.push(Change::new(Kind::AddNet, &n.name, None, on_net.get(n.name.as_str()).map(|p| crate::commands::footprint::few(p))));
    }
    out.extend(old.nets.iter().filter(|n| b.net(&n.name).is_none()).map(|n| Change::new(Kind::RemoveNet, &n.name, None, some("not in the schematic and not used on the board"))));
    constraints(old, b, &mut out);
    needs(old, b, followed, &mut out);
    out
}

/// Differential pairs, net classes, impedance profiles and rules.
fn constraints(old: &Board, b: &Board, out: &mut Vec<Change>) {
    for p in old.pairs.iter().filter(|p| !b.pairs.contains(p)) {
        out.push(Change::new(Kind::RemoveDifferentialPair, &p.name, Some(pair_text(p)), None));
    }
    for p in b.pairs.iter().filter(|p| !old.pairs.contains(p)) {
        out.push(Change::new(Kind::AddDifferentialPair, &p.name, None, Some(pair_text(p))));
    }
    let member = |kind: Kind, class: &str, net: &String| {
        let (from, to) = if kind == Kind::AddNetClassMember { (None, Some(net.clone())) } else { (Some(net.clone()), None) };
        Change { id: kind.id(&format!("{class}/{net}")), ..Change::new(kind, class, from, to) }
    };
    for c in &b.classes {
        let was = old.classes.iter().find(|o| o.name == c.name);
        if was.is_none() {
            out.push(Change::new(Kind::AddNetClass, &c.name, None, Some(crate::commands::footprint::few(&c.nets))));
        }
        let had: &[String] = was.map_or(&[], |o| &o.nets);
        out.extend(had.iter().filter(|n| !c.nets.contains(n)).map(|n| member(Kind::RemoveNetClassMember, &c.name, n)));
        out.extend(c.nets.iter().filter(|n| !had.contains(n)).map(|n| member(Kind::AddNetClassMember, &c.name, n)));
    }
    for p in b.impedance.iter().filter(|p| !old.impedance.iter().any(|o| o.name == p.name)) {
        let kind = if p.differential { "Differential" } else { "Single ended" };
        out.push(Change::new(Kind::AddImpedanceProfile, &p.name, None, Some(format!("{kind}, {} Ω", p.target))));
    }
    // An update only adds rules at the end, so each old one is where it was.
    for (i, r) in b.rules.iter().enumerate() {
        match old.rules.get(i) {
            None => out.push(Change::new(Kind::AddRule, r.name(), None, Some(new_rule(b, r)))),
            Some(o) if rule_differs(o, r) => {
                let (from, to) = rule_texts(old, o, b, r);
                out.push(Change::new(Kind::ChangeRule, r.name(), Some(from), Some(to)));
            }
            Some(_) => {}
        }
    }
}

/// Fill in `needs`: what a change cannot be made without, of the changes listed.
fn needs(old: &Board, b: &Board, followed: &Followed, out: &mut [Change]) {
    let listed: HashSet<String> = out.iter().map(|c| c.id.clone()).collect();
    // A name is free once the part that had it is gone or renamed.
    let mut frees: HashMap<String, Vec<String>> = HashMap::new();
    for c in out.iter().filter(|c| matches!(c.kind, Kind::RemoveComponent | Kind::ChangeDesignator)) {
        frees.entry(c.object.clone()).or_default().push(c.id.clone());
    }
    // A class, pair or rule takes a net's new name only when all its pads went there.
    let went: Vec<Vec<String>> = followed.iter().map(|(from, to, _)| {
        let moved = out.iter().filter(|c| c.kind == Kind::ChangePadNet && c.from.as_ref() == Some(from) && c.to.as_ref() == Some(to)).map(|c| c.id.clone());
        let gone = old.components.iter().filter(|c| pads(old, c).iter().any(|p| p.1 == Some(from))).map(|c| Kind::RemoveComponent.id(&c.designator));
        moved.chain(gone).collect()
    }).collect();
    let follows = |what: String, net: Option<&String>| -> Vec<String> {
        followed.iter().zip(&went).filter(|((from, to, on), _)| on.contains(&what) && net.is_none_or(|n| n == from || n == to)).flat_map(|(_, pads)| pads.iter().cloned()).collect()
    };
    // A net goes only when all that used it has left it.
    let mut held: HashMap<String, Vec<String>> = HashMap::new();
    for c in out.iter() {
        match c.kind {
            Kind::ChangePadNet | Kind::RemoveNetClassMember => held.entry(c.from.clone().unwrap_or_default()).or_default().push(c.id.clone()),
            Kind::RemoveDifferentialPair => old.pairs.iter().filter(|p| p.name == c.object).flat_map(|p| [&p.positive, &p.negative]).for_each(|n| held.entry(n.clone()).or_default().push(c.id.clone())),
            Kind::ChangeRule => old.rules.iter().filter(|r| r.name() == c.object).flat_map(|r| [r.scope1(), r.scope2()]).flat_map(nets_named).for_each(|n| held.entry(n).or_default().push(c.id.clone())),
            _ => {}
        }
    }
    for c in &old.components {
        let gone = [Kind::RemoveComponent, Kind::ChangeFootprint].map(|k| k.id(&c.designator));
        for (_, net) in pads(old, c) {
            if let Some(n) = net { held.entry(n.to_string()).or_default().extend(gone.iter().cloned()) }
        }
    }
    let rules: HashMap<&str, &Rule> = b.rules.iter().map(|r| (r.name(), r)).collect();
    for c in out.iter_mut() {
        let mut add: Vec<String> = vec![];
        let to = c.to.clone();
        match c.kind {
            Kind::AddComponent => add.extend(frees.get(&c.object).into_iter().flatten().cloned()),
            Kind::ChangeDesignator => add.extend(to.and_then(|to| frees.get(&to)).into_iter().flatten().cloned()),
            Kind::RemoveNet => add.extend(held.remove(&c.object).unwrap_or_default()),
            Kind::ChangePadNet => add.extend(to.map(|n| Kind::AddNet.id(&n))),
            Kind::AddDifferentialPair | Kind::RemoveDifferentialPair => {
                add.extend(follows(format!("differential pair {}", c.object), None));
                if c.kind == Kind::AddDifferentialPair {
                    add.push(Kind::RemoveDifferentialPair.id(&c.object));
                    add.extend(b.pairs.iter().filter(|p| p.name == c.object).flat_map(|p| [&p.positive, &p.negative]).map(|n| Kind::AddNet.id(n)));
                }
            }
            Kind::AddNetClassMember | Kind::RemoveNetClassMember => {
                add.extend(follows(format!("class {}", c.object), c.to.as_ref().or(c.from.as_ref())));
                add.push(Kind::AddNetClass.id(&c.object));
                add.extend(to.map(|n| Kind::AddNet.id(&n)));
            }
            Kind::AddRule | Kind::ChangeRule => {
                add.extend(follows(format!("rule {}", c.object), None));
                if let Some(r) = rules.get(c.object.as_str()) {
                    add.extend(r.get("IMPEDANCEPROFILE").map(|p| Kind::AddImpedanceProfile.id(p)));
                    add.extend(b.classes.iter().filter(|k| r.scope1().contains(&format!("'{}'", k.name.replace('\'', "")))).map(|k| Kind::AddNetClass.id(&k.name)));
                }
            }
            _ => {}
        }
        for id in add {
            if id != c.id && listed.contains(&id) && !c.needs.contains(&id) { c.needs.push(id) }
        }
    }
}

/// `b`'s own list where it holds the same things as `old`'s, in the old order.
fn keep_order<T: Clone + PartialEq>(old: &[T], new: &mut Vec<T>) {
    if new.len() == old.len() && old.iter().all(|x| new.contains(x)) { *new = old.to_vec() }
}

/// Undo the left-out changes that the update makes in one go with others.
fn take_back(old: &Board, b: &mut Board, gate: &Gate) {
    let was: HashMap<Id, &pcb::Component> = old.components.iter().map(|c| (c.id, &**c)).collect();
    for c in &mut b.components {
        let Some(o) = was.get(&c.id) else { continue };
        let back: Vec<String> = param_changes(&o.params, &c.params).into_iter().filter(|(name, ..)| { let (kind, key) = param_key(&c.designator, name); !gate.may(kind, &key) }).map(|p| p.0.to_string()).collect();
        if !back.is_empty() {
            let ps = &mut c.params;
            for name in back {
                match (o.params.iter().find(|p| p.name.eq_ignore_ascii_case(&name)), ps.iter().position(|p| p.name.eq_ignore_ascii_case(&name))) {
                    (Some(p), Some(k)) => ps[k] = p.clone(),
                    (Some(p), None) => ps.push(p.clone()),
                    (None, _) => ps.retain(|p| !p.name.eq_ignore_ascii_case(&name)),
                }
            }
            keep_order(&o.params, ps);
        }
        if o.designator != c.designator && !gate.may(Kind::ChangeDesignator, &o.designator) {
            crate::commands::edit2::rename(c, o.designator.clone());
        }
    }
    let kept: Vec<pcb::DiffPair> = old.pairs.iter().filter(|p| !b.pairs.contains(p) && !gate.may(Kind::RemoveDifferentialPair, &p.name)).cloned().collect();
    b.pairs.retain(|p| old.pairs.contains(p) || gate.may(Kind::AddDifferentialPair, &p.name));
    // What the schematic brought stays the schematic's, to be offered again.
    let owned = &mut b.schematic_constraints;
    owned.pairs.retain(|p| b.pairs.contains(p));
    owned.pairs.extend(kept.iter().filter(|p| old.schematic_constraints.pairs.contains(p)).cloned());
    keep_order(&old.schematic_constraints.pairs, &mut owned.pairs);
    b.pairs.extend(kept);
    keep_order(&old.pairs, &mut b.pairs);
    take_back_classes(old, b, gate);
    b.impedance.retain(|p| old.impedance.iter().any(|o| o.name == p.name) || gate.may(Kind::AddImpedanceProfile, &p.name));
    for (r, o) in b.rules.iter_mut().zip(&old.rules) {
        if rule_differs(o, r) && !gate.may(Kind::ChangeRule, r.name()) {
            let at = r.priority();
            *r = o.clone();
            if o.priority() != at { r.set_priority(at) }
        }
    }
    for i in (old.rules.len()..b.rules.len()).rev() {
        if gate.may(Kind::AddRule, b.rules[i].name()) { continue }
        // The new rule came before the others of its kind, which move up again.
        let gone = b.rules.remove(i);
        for r in b.rules.iter_mut().filter(|r| r.kind() == gone.kind() && r.priority() > gone.priority()) {
            r.set_priority(r.priority() - 1);
        }
    }
}

fn take_back_classes(old: &Board, b: &mut Board, gate: &Gate) {
    let key = |class: &str, net: &str| format!("{class}/{net}");
    let find = |all: &[pcb::NetClass], name: &str| all.iter().find(|c| c.name == name).map(|c| c.nets.clone()).unwrap_or_default();
    let owned = &mut b.schematic_constraints.members;
    for c in &mut b.classes {
        let (had, had_owned) = (find(&old.classes, &c.name), find(&old.schematic_constraints.members, &c.name));
        let kept: Vec<String> = had.iter().filter(|n| !c.nets.contains(n) && !gate.may(Kind::RemoveNetClassMember, &key(&c.name, n))).cloned().collect();
        c.nets.retain(|n| had.contains(n) || gate.may(Kind::AddNetClassMember, &key(&c.name, n)));
        let mut own = find(owned, &c.name);
        own.retain(|n| c.nets.contains(n));
        own.extend(kept.iter().filter(|n| had_owned.contains(n)).cloned());
        keep_order(&had_owned, &mut own);
        match owned.iter_mut().find(|m| m.name == c.name) {
            Some(m) => m.nets = own,
            None => owned.push(pcb::NetClass { name: c.name.clone(), nets: own }),
        }
        c.nets.extend(kept);
        keep_order(&had, &mut c.nets);
    }
    b.classes.retain(|c| old.classes.iter().any(|o| o.name == c.name) || gate.may(Kind::AddNetClass, &c.name));
    owned.retain(|m| !m.nets.is_empty() && b.classes.iter().any(|c| c.name == m.name));
    keep_order(&old.schematic_constraints.members, owned);
}
