//! The net classes and the design rules that KiCad keeps in the project's settings (`.kicad_pro`).

use super::custom::tidy;
use super::form::{Entry, Held, align, kinds, unlike};
use super::json::{Json, Step, get};
use super::rules::Plan;
use crate::project::nets::unescaped;
use crate::project::pattern::Pattern;
use crate::project::rules::CHECKS;
use coppercraft_model::pcb::{NetClass, RuleKind};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

const CLASSES: [Step; 2] = [Step::Key("net_settings"), Step::Key("classes")];
const PATTERNS: [Step; 2] = [Step::Key("net_settings"), Step::Key("netclass_patterns")];
const ASSIGNED: [Step; 2] = [Step::Key("net_settings"), Step::Key("netclass_assignments")];
const DESIGN: [Step; 2] = [Step::Key("board"), Step::Key("design_settings")];

/// What a net class says that is a rule here.
pub(super) const CLASS_KEYS: [&str; 6] = ["clearance", "track_width", "via_diameter", "via_drill", "diff_pair_gap", "diff_pair_width"];

/// The values of the board's settings that are rules here, by the list they are in.
pub(super) fn written() -> [(&'static str, Vec<&'static str>); 2] {
    let least = super::custom::KINDS.iter().flat_map(places).filter_map(|(_, p)| if let Place::Design(k) = p { Some(*k) } else { None });
    [("rules", least.chain(["min_clearance"]).collect()), ("rule_severities", CHECKS.iter().map(|(c, _)| *c).collect())]
}

fn on<'a>(path: &[Step<'a>], more: &[Step<'a>]) -> Vec<Step<'a>> {
    [path, more].concat()
}

/// Where KiCad has a value of a rule.
#[derive(Debug, Clone, PartialEq)]
enum Slot {
    /// The least values of the whole board.
    Design(&'static str),
    /// A net class.
    Class(String, &'static str),
    /// The board's setup.
    Setup(usize),
}

/// A place, the value a rule has for it, and whether the file has another one.
type Need = (Slot, Option<Held>, bool);

enum Place {
    Design(&'static str),
    Class(&'static str),
    Setup(usize),
}

/// The values of a kind of rule that the settings have, by our keys.
fn places(kind: &RuleKind) -> &'static [(&'static str, Place)] {
    use Place::{Class, Design, Setup};
    match kind {
        RuleKind::Clearance => &[("GAP", Class("clearance"))],
        RuleKind::Width => &[("MINLIMIT", Design("min_track_width")), ("PREFEREDWIDTH", Class("track_width"))],
        RuleKind::RoutingVias => &[("MINWIDTH", Design("min_via_diameter")), ("WIDTH", Class("via_diameter")), ("HOLEWIDTH", Class("via_drill"))],
        RuleKind::DiffPairsRouting => &[("MINLIMIT", Design("min_track_width")), ("MOSTFREQGAP", Class("diff_pair_gap")), ("PREFWIDTH", Class("diff_pair_width"))],
        RuleKind::HoleSize => &[("MINLIMIT", Design("min_through_hole_diameter"))],
        RuleKind::MinimumAnnularRing => &[("MINIMUMRING", Design("min_via_annular_width"))],
        RuleKind::HoleToHoleClearance => &[("GAP", Design("min_hole_to_hole"))],
        RuleKind::SilkToSilkClearance => &[("SILKTOSILKCLEARANCE", Design("min_silk_clearance"))],
        RuleKind::BoardOutlineClearance => &[("GAP", Design("min_copper_edge_clearance"))],
        RuleKind::PolygonConnect => &[("MINIMUMENTRIES", Design("min_resolved_spokes"))],
        RuleKind::SolderMaskExpansion => &[("EXPANSION", Setup(0))],
        RuleKind::MinimumSolderMaskSliver => &[("MINSOLDERMASKWIDTH", Setup(1))],
        RuleKind::PasteMaskExpansion => &[("EXPANSION", Setup(2))],
        _ => &[],
    }
}

/// Whether the settings have a place for the rule of this entry: a whole-board or net-class rule
/// of a kind they hold.
pub(super) fn fits(e: &Entry) -> bool {
    e.class().is_some() && !places(&e.kind).is_empty()
}

/// The values the settings have for a rule of this scope.
fn slots(e: &Entry) -> impl Iterator<Item = (&'static str, Slot)> {
    let class = e.class().map(str::to_string);
    places(&e.kind).iter().filter_map(move |(key, place)| Some((*key, match place {
        Place::Design(k) => Slot::Design(k),
        Place::Class(k) => Slot::Class(class.clone()?, k),
        Place::Setup(i) => Slot::Setup(*i),
    })))
}

/// What the import calls the rule that the settings make of this kind and scope.
fn usual_name(e: &Entry) -> Option<String> {
    Some(match e.class()? {
        "Default" => e.kind.to_string(),
        c => format!("{}_{c}", e.kind),
    })
}

/// The places of the net class `name` among the classes.
fn places_of(pro: &Json, name: &str) -> Vec<usize> {
    get(pro.value(), &CLASSES).and_then(Value::as_array).into_iter().flatten().enumerate().filter(|(_, c)| c["name"].as_str() == Some(name)).map(|(i, _)| i).collect()
}

/// The nets given to classes one by one: each with its classes.
fn assigned(pro: &Json) -> Vec<(String, Vec<String>, bool)> {
    let all = get(pro.value(), &ASSIGNED).and_then(Value::as_object);
    all.into_iter().flatten().map(|(net, of)| {
        let classes = of.as_array().map_or(vec![of], |of| of.iter().collect());
        (net.clone(), classes.into_iter().filter_map(Value::as_str).map(str::to_string).collect(), of.is_array())
    }).collect()
}

/// Calls the class `old` by its `new` name, or takes it out.
fn rename(pro: &mut Json, old: &str, new: Option<&str>) {
    for i in places_of(pro, old).into_iter().rev() {
        match new {
            Some(new) => pro.put(&on(&CLASSES, &[Step::At(i), Step::Key("name")]), &json!(new)),
            None => pro.cut(&on(&CLASSES, &[Step::At(i)])),
        }
    }
    let patterns = get(pro.value(), &PATTERNS).and_then(Value::as_array).into_iter().flatten().enumerate().filter(|(_, p)| p["netclass"].as_str() == Some(old)).map(|(i, _)| i).collect::<Vec<_>>();
    for i in patterns.into_iter().rev() {
        match new {
            Some(new) => pro.put(&on(&PATTERNS, &[Step::At(i), Step::Key("netclass")]), &json!(new)),
            None => pro.cut(&on(&PATTERNS, &[Step::At(i)])),
        }
    }
    for (net, classes, list) in assigned(pro) {
        for i in (0..classes.len()).rev().filter(|i| classes[*i] == old) {
            let whole = on(&ASSIGNED, &[Step::Key(&net)]);
            let one = if list { on(&whole, &[Step::At(i)]) } else { whole.clone() };
            match new {
                Some(new) => pro.put(&one, &json!(new)),
                None if classes.len() == 1 => pro.cut(&whole),
                None => pro.cut(&one),
            }
        }
    }
}

impl Plan<'_> {
    /// Writes the net classes `now` and their nets into the settings, which were read as `was`. A class
    /// with another name and the same nets is that class renamed.
    pub(super) fn classes(&mut self, was: &[NetClass], now: &[NetClass], old_nets: &HashSet<&str>) -> Result<(), String> {
        let set = |c: &NetClass| c.nets.iter().cloned().collect::<BTreeSet<String>>();
        let gone: Vec<&NetClass> = was.iter().filter(|c| !now.iter().any(|n| n.name == c.name)).collect();
        let new: Vec<&NetClass> = now.iter().filter(|c| !was.iter().any(|w| w.name == c.name)).collect();
        for c in &gone {
            let alike = |of: &[&NetClass]| of.iter().filter(|n| set(n) == set(c)).count();
            // The only class that goes and the only one that comes are one that was renamed, if it has all the nets.
            let grown = new.first().filter(|n| gone.len() == 1 && new.len() == 1 && set(n).is_superset(&set(c)));
            let to = new.iter().find(|n| set(n) == set(c)).filter(|_| alike(&new) == 1 && alike(&gone) == 1).or(grown).filter(|_| !c.nets.is_empty());
            if let Some(to) = to {
                self.names.renamed.push((c.name.clone(), to.name.clone()));
                self.frozen.extend(self.dru.rename(&c.name, &to.name));
            }
            rename(&mut self.pro, &c.name, to.map(|t| &*t.name));
        }
        for c in now {
            if !places_of(&self.pro, &c.name).is_empty() {
                continue;
            }
            let all = get(self.pro.value(), &CLASSES).and_then(Value::as_array).cloned().unwrap_or_default();
            // Default has the largest number there is, and is always last.
            let next = all.iter().filter(|c| c["name"].as_str() != Some("Default")).filter_map(|c| c["priority"].as_i64()).max().map_or(0, |p| p + 1);
            self.pro.put(&on(&CLASSES, &[Step::At(all.len())]), &json!({"name": c.name, "priority": next}));
        }
        let there = self.said()?.classes;
        for c in now {
            let have: BTreeSet<String> = there.iter().filter(|t| t.name == c.name).flat_map(set).collect();
            // What a pattern finds among nets that are new here stays: nobody took it out.
            let out: Vec<String> = have.difference(&set(c)).filter(|n| old_nets.contains(n.as_str())).cloned().collect();
            if !out.is_empty() {
                self.taken_out(&c.name, &out);
            }
        }
        let there = self.said()?.classes;
        for c in now {
            let have: BTreeSet<String> = there.iter().filter(|t| t.name == c.name).flat_map(set).collect();
            for net in set(c).difference(&have) {
                self.put_in(&c.name, net);
            }
        }
        Ok(())
    }

    /// Takes `nets` out of a class: with the patterns that find them, which [`Plan::put_in`] makes up for.
    fn taken_out(&mut self, class: &str, nets: &[String]) {
        let patterns = get(self.pro.value(), &PATTERNS).and_then(Value::as_array).cloned().unwrap_or_default();
        for (i, p) in patterns.iter().enumerate().rev() {
            let finds = p["pattern"].as_str().map(|t| Pattern::new(&unescaped(t)));
            if p["netclass"].as_str() == Some(class) && finds.is_some_and(|p| nets.iter().any(|n| p.fits(n))) {
                self.pro.cut(&on(&PATTERNS, &[Step::At(i)]));
            }
        }
        for (net, classes, list) in assigned(&self.pro).into_iter().filter(|(n, ..)| nets.contains(&unescaped(n))) {
            let whole = on(&ASSIGNED, &[Step::Key(&net)]);
            if classes.iter().all(|c| c == class) {
                self.pro.cut(&whole);
            } else if list {
                for i in (0..classes.len()).rev().filter(|i| classes[*i] == class) {
                    self.pro.cut(&on(&whole, &[Step::At(i)]));
                }
            }
        }
    }

    /// Puts a net into a class, by its name where that is a pattern for it alone.
    fn put_in(&mut self, class: &str, net: &str) {
        let Some(name) = self.kicad_net(net).map(str::to_string) else { return };
        let pattern = Pattern::new(&unescaped(&name));
        if !pattern.unknown() && self.on.nets.iter().all(|n| pattern.fits(&n.name) == (n.name == net)) {
            let len = get(self.pro.value(), &PATTERNS).and_then(Value::as_array).map_or(0, Vec::len);
            return self.pro.put(&on(&PATTERNS, &[Step::At(len)]), &json!({"netclass": class, "pattern": name}));
        }
        let had = assigned(&self.pro).into_iter().find(|(n, ..)| unescaped(n) == net);
        let (name, mut classes) = had.map_or((name, vec![]), |(n, c, _)| (n, c));
        classes.push(class.into());
        self.pro.put(&on(&ASSIGNED, &[Step::Key(&name)]), &json!(classes));
    }

    /// Turns KiCad's checks on and off as the rules here say.
    pub(super) fn severities(&mut self) {
        let path = |check| on(&DESIGN, &[Step::Key("rule_severities"), Step::Key(check)]);
        for (check, kinds) in CHECKS {
            let of: Vec<&Entry> = self.here.iter().filter(|e| kinds.contains(&e.kind)).collect();
            let off = of.iter().filter(|e| e.values.contains_key("DRCCHECK")).count();
            let is = get(self.pro.value(), &path(check)).and_then(Value::as_str) == Some("ignore");
            if off > 0 && off == of.len() && !is {
                self.pro.put(&path(check), &json!("ignore"));
            } else if off == 0 && is && !of.is_empty() {
                self.pro.put(&path(check), &json!(if check.starts_with("silk") { "warning" } else { "error" }));
            }
        }
    }

    /// Gives the settings the values the rules here have, as far as each has a place there and all the
    /// rules that share it agree. One value can change what another rule is read as, so it takes turns.
    pub(super) fn values(&mut self) -> Result<(), String> {
        for _ in 0..8 {
            let file = self.said()?;
            let (mut needs, mut cut): (Vec<Need>, Vec<Slot>) = (vec![], vec![]);
            for (_, a, b) in kinds(&self.here, &file.entries) {
                let (pairs, _) = align(a, b);
                for (e, f) in a.iter().zip(&pairs).filter_map(|(e, f)| Some((e, &b[(*f)?]))).filter(|(e, f)| e.same_scopes(f) && file.of(f).is_none()) {
                    let other = unlike(&e.values, &f.values);
                    needs.extend(slots(f).map(|(key, slot)| (slot, e.values.get(key).cloned(), other.contains(&key))));
                }
                let like = |x: &Entry, all: &[Entry]| all.iter().any(|y| y.same_scopes(x));
                for f in b.iter().filter(|f| file.of(f).is_none() && !like(f, a) && !matches!(f.class(), None | Some("Default"))) {
                    cut.extend(slots(f).map(|(_, slot)| slot).filter(|s| matches!(s, Slot::Class(..))));
                }
                for e in a.iter().filter(|e| e.on() && !b.iter().any(|f| file.of(f).is_none() && f.same_scopes(e)) && usual_name(e).is_some_and(|n| n.eq_ignore_ascii_case(&e.name))) {
                    needs.extend(slots(e).filter_map(|(key, slot)| Some((slot, Some(e.values.get(key)?.clone()), true))));
                }
            }
            let before = (self.pro.text().to_string(), self.setup);
            for (slot, want, _) in needs.iter().filter(|(_, _, differs)| *differs) {
                let agree = needs.iter().filter(|(s, ..)| s == slot).all(|(_, w, _)| match (w, want) {
                    (Some(a), Some(b)) => a.is(b),
                    (a, b) => a.is_none() && b.is_none(),
                });
                if agree {
                    self.set(slot, want.as_ref());
                }
            }
            for slot in &cut {
                if let Slot::Class(class, key) = slot && !needs.iter().any(|(s, ..)| s == slot) {
                    for i in places_of(&self.pro, class) {
                        self.pro.cut(&on(&CLASSES, &[Step::At(i), Step::Key(key)]));
                    }
                }
            }
            if before == (self.pro.text().to_string(), self.setup) {
                break;
            }
        }
        Ok(())
    }

    fn set(&mut self, slot: &Slot, want: Option<&Held>) {
        let value = match want {
            Some(Held::Length(l)) => json!(tidy(*l)),
            Some(Held::Text(t)) => match t.parse::<i64>() {
                Ok(n) => json!(n),
                Err(_) => return,
            },
            None => json!(0.0),
        };
        match slot {
            Slot::Design(key) => self.pro.put(&on(&DESIGN, &[Step::Key("rules"), Step::Key(key)]), &value),
            Slot::Setup(i) => self.setup[*i] = value.as_f64().unwrap_or(0.0),
            Slot::Class(class, key) => {
                // No size is no value, but no gap is one.
                let Some(i) = places_of(&self.pro, class).first().copied().filter(|_| want.is_some() || *key == "clearance") else { return };
                self.pro.put(&on(&CLASSES, &[Step::At(i), Step::Key(key)]), &value);
                let least = on(&DESIGN, &[Step::Key("rules"), Step::Key("min_clearance")]);
                if *key == "clearance" && get(self.pro.value(), &least).and_then(Value::as_f64).is_some_and(|l| value.as_f64().is_some_and(|v| v < l)) {
                    self.pro.put(&least, &value);
                }
            }
        }
    }
}
