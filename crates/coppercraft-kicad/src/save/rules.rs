//! The design rules and net classes of a board, written into KiCad's settings and custom rules. After
//! each step the files are read as the import does, and the way that comes nearest to the rules here is taken.

use super::board::named;
use super::stack::{followed, moved_names};
use super::told;
use super::compare::Report;
use super::custom::{Custom, Of, sayable, written};
use super::form::{Entry, Names, align, dead, distance, entries, kinds, of, unlike};
use super::json::Json;
use super::own::is_own;
use crate::layers::LayerMap;
use crate::project::rules::{Ground, said};
use coppercraft_model::pcb::{Board, NetClass, RuleKind};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The texts that hold the rules, and the board's setup: `pad_to_mask_clearance`, `solder_mask_min_width`
/// and `pad_to_paste_clearance`.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Files {
    pub pro: Option<String>,
    pub dru: Option<String>,
    pub setup: [f64; 3],
}

/// What [`save`] made.
#[derive(Default)]
pub(super) struct Saved {
    pub files: Files,
    /// The net classes that have another name now.
    pub renamed: Vec<(String, String)>,
    /// The custom rules that name a copper layer that is elsewhere now, each with what to say of it.
    pub stale: Vec<(String, String)>,
}

/// The rules as the files say them.
pub(super) struct Told {
    pub entries: Vec<Entry>,
    pub classes: Vec<NetClass>,
    /// The custom rule that each rule is of.
    from: Vec<Option<Of>>,
}

impl Told {
    /// The custom rule `e` is of. None for one of the settings.
    pub fn of(&self, e: &Entry) -> Option<Of> {
        self.from.get(e.rule).copied().flatten()
    }
}

pub(super) struct Plan<'a> {
    pub on: Ground<'a>,
    /// KiCad's names of the nets.
    nets: Vec<String>,
    pub names: Names,
    /// The rules here, but for those of pads.
    pub here: Vec<Entry>,
    pub pro: Json,
    pub dru: Custom,
    pub setup: [f64; 3],
    /// The custom rules that name a net class by a name it has no more, as they cannot hold the new one.
    pub frozen: Vec<Of>,
}

/// The copper layers of a board, top to bottom, by KiCad's names and by ours.
pub(super) fn copper(b: &Board) -> Vec<(String, String)> {
    LayerMap::new(b).copper.into_iter().map(|(_, k, _, user)| { let user = user.unwrap_or_else(|| k.clone()); (k, user) }).collect()
}

fn of_board(b: &Board, renamed: &[(String, String)]) -> (Names, Vec<Entry>) {
    but_own(b, renamed, &[])
}

/// The rules of `b`, but for those made of what the pads of `on` say.
fn but_own(b: &Board, renamed: &[(String, String)], on: &[&Board]) -> (Names, Vec<Entry>) {
    let names = Names { copper: copper(b), renamed: renamed.to_vec() };
    let all = entries(b.rules.iter().filter(|r| !is_own(r, on)), &names);
    (names, all)
}

fn same_classes(a: &[NetClass], b: &[NetClass]) -> bool {
    let all = |v: &[NetClass]| v.iter().map(|c| (c.name.clone(), c.nets.iter().cloned().collect::<BTreeSet<_>>())).collect::<BTreeMap<_, _>>();
    all(a) == all(b)
}

/// The files with the rules and net classes of `now` in them, and the classes that have another name:
/// `files` were read as `was`. They are as they were when no rule and no class was changed.
pub(super) fn save(files: &Files, was: &Board, now: &Board, names: &[String]) -> Result<Saved, String> {
    let moved = moved_names(was, now);
    let now = &followed(was, now);
    let own = |v: Vec<Entry>| v.into_iter().filter(|e| !e.of_pads()).collect::<Vec<_>>();
    let (before, (layers, here)) = (own(of_board(was, &[]).1), of_board(now, &[]));
    let here = own(here);
    let alike = before.len() == here.len() && before.iter().zip(&here).all(|(a, b)| a.kind == b.kind && a.same(b));
    if alike && same_classes(&was.classes, &now.classes) && moved.is_empty() {
        return Ok(Saved { files: files.clone(), ..Saved::default() });
    }
    // Without settings KiCad takes its own, as with empty ones.
    let pro = files.pro.as_deref().unwrap_or("{}");
    let on = Ground { file: &now.file, nets: &now.nets, copper: layers.copper.clone(), setup: files.setup, blind: false };
    let dru = Custom::read(files.dru.as_deref().unwrap_or(""))?;
    let mut p = Plan { on, nets: named(was, now, names), names: layers, here, pro: Json::new(pro)?, dru, setup: files.setup, frozen: vec![] };
    let stale = p.relayer(was, &moved)?;
    let old: HashSet<&str> = was.nets.iter().map(|n| n.name.as_str()).collect();
    p.classes(&was.classes, &now.classes, &old)?;
    if !p.names.renamed.is_empty() {
        p.here = own(of_board(now, &p.names.renamed).1);
    }
    p.severities();
    p.values()?;
    let mut all: Vec<RuleKind> = vec![];
    p.here.iter().for_each(|e| if !all.contains(&e.kind) { all.push(e.kind.clone()) });
    p.said()?.entries.iter().for_each(|e| if !all.contains(&e.kind) { all.push(e.kind.clone()) });
    for kind in &all {
        p.custom(kind)?;
    }
    let dru = p.dru.text();
    let dru = if files.dru.is_none() && dru.is_empty() { None } else { Some(dru) };
    let pro = Some(p.pro.text().to_string()).filter(|t| files.pro.is_some() || t != pro);
    Ok(Saved { files: Files { pro, dru, setup: p.setup }, renamed: p.names.renamed, stale })
}

/// The most places tried for the border between custom rules and those of the settings.
const TRIES: usize = 64;

impl Plan<'_> {
    /// Names the copper layers in the custom rules as they are called now, in those that are read. The
    /// others, and those of a layer that is taken out, are given back to be named.
    fn relayer(&mut self, was: &Board, moved: &[(String, Option<String>)]) -> Result<Vec<(String, String)>, String> {
        if moved.is_empty() {
            return Ok(vec![]);
        }
        let on = Ground { file: self.on.file, nets: &was.nets, copper: copper(was), setup: self.setup, blind: false };
        let text = self.dru.text();
        let (rules, _) = said(&on, self.pro.value(), Some(&*text).filter(|t| !t.is_empty()))?;
        let blocks = self.dru.rules();
        let read: Vec<Of> = rules.iter().filter_map(|(_, at)| at.and_then(|at| blocks.get(at).copied())).collect();
        let to: Vec<(String, String)> = moved.iter().filter_map(|(a, b)| Some((a.clone(), b.clone()?))).collect();
        let mut stale = vec![];
        for block in blocks {
            let Some(raw) = self.dru.raw(block).map(str::to_lowercase) else { continue };
            let read = read.contains(&block);
            let left: Vec<&str> = moved.iter().filter(|(a, b)| raw.contains(&a.to_lowercase()) && (!read || b.is_none())).map(|(a, _)| &**a).collect();
            if !left.is_empty() {
                let name = self.dru.name_of(block);
                stale.push((name, format!("it names {}, which is another layer of the copper now or none: correct it in KiCad (Board Setup > Custom Rules)", left.join(", "))));
            }
            if read {
                self.dru.relayer(block, &to);
            }
        }
        Ok(stale)
    }

    pub fn said(&self) -> Result<Told, String> {
        self.with(&self.dru)
    }

    fn with(&self, dru: &Custom) -> Result<Told, String> {
        let on = Ground { file: self.on.file, nets: self.on.nets, copper: self.on.copper.clone(), setup: self.setup, blind: false };
        let text = dru.text();
        let (rules, classes) = said(&on, self.pro.value(), Some(&*text).filter(|t| !t.is_empty()))?;
        let blocks = dru.rules();
        let from = rules.iter().map(|(_, at)| at.and_then(|at| blocks.get(at).copied())).collect();
        let names = Names { copper: self.names.copper.clone(), renamed: vec![] };
        Ok(Told { entries: entries(rules.iter().map(|r| &r.0), &names), classes, from })
    }

    /// KiCad's name of a net.
    pub fn kicad_net(&self, net: &str) -> Option<&str> {
        self.on.nets.iter().position(|n| n.name.eq_ignore_ascii_case(net)).and_then(|i| self.nets.get(i)).map(String::as_str)
    }

    /// Puts what the settings do not say of a kind of rule into custom rules. These stand above the
    /// settings, so of the rules here the first so many are custom ones.
    fn custom(&mut self, kind: &RuleKind) -> Result<(), String> {
        let file = self.said()?;
        let (here, there) = (of(&self.here, kind), of(&file.entries, kind));
        if align(here, there).1 == 0 {
            return Ok(());
        }
        let mut best = (distance(&self.here, &file.entries), None);
        let borders = (0..=here.len()).filter(|i| *i == 0 || *i == here.len() || here[*i].rule != here[*i - 1].rule);
        for border in borders.take(TRIES) {
            let dru = self.tried(kind, &file, border);
            let cost = distance(&self.here, &self.with(&dru)?.entries);
            if cost < best.0 {
                best = (cost, Some(dru));
            }
        }
        if let Some(dru) = best.1 {
            self.dru = dru;
        }
        Ok(())
    }

    /// The custom rules, when the rules of `kind` here are among them up to `border`.
    fn tried(&self, kind: &RuleKind, file: &Told, border: usize) -> Custom {
        let (here, there) = (of(&self.here, kind), of(&file.entries, kind));
        let net = |n: &str| self.kicad_net(n).unwrap_or(n).to_string();
        let mut out = self.dru.clone();
        let (pairs, _) = align(here, there);
        let twin: HashMap<usize, usize> = pairs.iter().enumerate().filter_map(|(i, j)| Some(((*j)?, i))).collect();
        // Which custom rule says each of ours.
        let mut stands: HashMap<usize, Of> = HashMap::new();
        for block in out.rules() {
            let all: Vec<(&Entry, Option<&Entry>)> = there.iter().enumerate().filter(|(_, f)| file.of(f) == Some(block)).map(|(j, f)| (f, twin.get(&j).filter(|i| **i < border).map(|i| &here[*i]))).collect();
            if all.is_empty() {
                continue;
            }
            let pairs: Vec<(&Entry, &Entry)> = all.iter().filter_map(|(f, e)| Some((*f, (*e)?))).collect();
            let rules: BTreeSet<usize> = pairs.iter().map(|(_, e)| e.rule).collect();
            if pairs.len() < all.len() {
                out.drop(block, kind);
                continue;
            }
            if !self.frozen.contains(&block) && pairs.iter().any(|(f, e)| !f.same_scopes(e)) {
                let ours: Vec<Entry> = here.iter().filter(|e| rules.contains(&e.rule)).cloned().collect();
                let new = written(&ours, &self.names, &net, out.raw(block)).ok().filter(|t| rules.len() == 1 && t.len() == 1);
                if !new.is_some_and(|t| out.replace(block, kind, &t[0])) {
                    out.drop(block, kind);
                    continue;
                }
            } else {
                if let Some((_, e)) = pairs.iter().find(|(f, e)| !f.name.eq_ignore_ascii_case(&e.name)) {
                    out.name(block, &e.name);
                }
                if let Some((f, e)) = pairs.iter().find(|(f, e)| !unlike(&f.values, &e.values).is_empty()) {
                    out.limit(block, kind, &f.values, &e.values);
                }
            }
            rules.into_iter().for_each(|r| { stands.insert(r, block); });
        }
        // Our rules in the order in which they decide, each as what is there of it or as new text.
        let mut row: Vec<(Option<Of>, Vec<String>)> = vec![];
        let mut i = 0;
        while i < border {
            let len = here[i..border].iter().take_while(|e| e.rule == here[i].rule).count();
            match stands.get(&here[i].rule) {
                Some(b) => if !row.iter().any(|r| r.0 == Some(*b)) { row.push((Some(*b), vec![])) },
                None if (i..i + len).all(|i| dead(here, i)) => {}
                None => row.push((None, written(&here[i..i + len], &self.names, &net, None).unwrap_or_default())),
            }
            i += len;
        }
        // A rule that is not read may be the stricter one, so what is new does not decide before it.
        let over: Vec<Of> = out.rules().into_iter().filter(|b| matches!(b, Of::File(_)) && !there.iter().any(|f| file.of(f) == Some(*b)) && out.limits(*b, kind)).collect();
        out.order(&row.iter().filter_map(|r| r.0).collect::<Vec<_>>());
        let mut next = out.rules().iter().filter_map(|r| if let Of::New(n) = r { Some(n + 1) } else { None }).max().unwrap_or(0);
        let (mut above, mut new) = (None, vec![]);
        for (block, texts) in row.into_iter().chain([(None, vec![])]) {
            new.extend(texts.into_iter().map(|t| { next += 1; (Of::New(next - 1), t) }));
            if let Some(b) = block {
                out.add(&std::mem::take(&mut new), Some(b), above, &over);
                above = Some(b);
            }
        }
        if !new.is_empty() {
            out.add(&new, None, above, &over);
        }
        out
    }
}

/// Name every rule and net class of `now` that the files, which were read `again`, do not say.
pub(super) fn compare(was: &Board, now: &Board, again: &Board, renamed: &[(String, String)], r: &mut Report) {
    let moved = followed(was, now);
    for (a, b) in now.rules.iter().zip(&moved.rules).filter(|(a, b)| (a.scope1(), a.scope2()) != (b.scope1(), b.scope2())) {
        r.warnings.push(format!("rule {}: in the KiCad files it stays with its copper, which is on another layer now, but here its scope still names the old place: change it here too, to {}", a.name(), [b.scope1(), b.scope2()].join(" / ")));
    }
    let now = &moved;
    let ((names, here), (_, file)) = (but_own(now, renamed, &[was, now]), but_own(again, &[], &[again]));
    for (old, new) in renamed.iter().filter(|(_, new)| sayable(new)).filter(|(old, _)| now.rules.iter().any(|r| format!("{} {}", r.scope1(), r.scope2()).to_lowercase().contains(&format!("'{}'", old.to_lowercase())))) {
        r.warnings.push(format!("the net class {old} is now {new}: in the KiCad files its rules go with it, but here they still name {old}, so change their scopes here too"));
    }
    let quoted = |c: &&NetClass| c.name.contains(['\'', '"']) && !was.classes.iter().any(|w| w.name == c.name);
    for c in now.classes.iter().filter(quoted) {
        r.warnings.push(format!("the net class {}: KiCad's custom rules have `?` for its quote, which any other character matches too", c.name));
    }
    for (_, a, b) in kinds(&here, &file) {
        let (pairs, _) = align(a, b);
        let mut told = BTreeSet::new();
        for (i, e) in a.iter().enumerate().filter(|(i, e)| !pairs[*i].is_some_and(|j| e.same(&b[j]))) {
            let what = match pairs[i].map(|j| &b[j]) {
                Some(f) => {
                    let mut values = unlike(&e.values, &f.values);
                    let check = values.iter().position(|v| *v == "DRCCHECK").map(|i| values.remove(i)).map(|_| {
                        let there = if f.values.contains_key("DRCCHECK") { "off" } else { "on" };
                        format!("KiCad turns a check on or off for all rules of a kind only, so it is still {there} for this one there")
                    });
                    let mut all = vec![];
                    if !e.same_scopes(f) { all.push("another scope".to_string()) }
                    if !e.name.eq_ignore_ascii_case(&f.name) { all.push(format!("the name {}", f.name)) }
                    if !values.is_empty() { all.push(format!("another {}", values.join(", "))) }
                    let other = (!all.is_empty()).then(|| format!("the KiCad files have it with {}", all.join(" and ")));
                    other.into_iter().chain(check).collect::<Vec<_>>().join("; ")
                }
                None if !e.on() => "it is off here, and is not in the KiCad files".into(),
                None if dead(a, i) => "it is not in the KiCad files; a rule above it always decides, so it is never used".into(),
                None => {
                    let ours: Vec<Entry> = a.iter().filter(|o| o.rule == e.rule).cloned().collect();
                    let why = written(&ours, &names, &|n| n.into(), None).err().map_or(String::new(), |w| format!(": {w}"));
                    format!("it is not in the KiCad files{why}")
                }
            };
            if told.insert(e.rule) {
                r.say(told::RULE, format!("rule {}", e.name), what);
            }
        }
        for (j, f) in b.iter().enumerate().filter(|(j, _)| !pairs.contains(&Some(*j)) && !dead(b, *j)) {
            // One of ours in more than one way is told of above.
            if !a.iter().any(|e| told.contains(&e.rule) && e.name.eq_ignore_ascii_case(&f.name)) && !b[..j].iter().any(|o| o.name == f.name && !pairs.contains(&b.iter().position(|x| std::ptr::eq(x, o)))) {
                r.say(told::RULE_LEFT, format!("rule {}", f.name), "the KiCad files have it, and it is not here");
            }
        }
    }
    let set = |c: &NetClass| c.nets.iter().cloned().collect::<BTreeSet<_>>();
    for c in &now.classes {
        let Some(twin) = again.classes.iter().find(|a| a.name == c.name) else {
            r.say(told::CLASS, format!("net class {}", c.name), "it is not in the KiCad files");
            continue;
        };
        // The nets are those the file has: one that nothing is on any more is in no class there.
        let left = |n: &String| !again.nets.iter().any(|x| x.name == *n) && was.classes.iter().any(|w| w.nets.contains(n));
        let (mut a, b) = (set(c), set(twin));
        a.retain(|n| !left(n));
        let list = |v: Vec<&String>| v.into_iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        for (what, nets) in [("in the KiCad files these nets are not in it", list(a.difference(&b).collect())), ("in the KiCad files it also has the nets", list(b.difference(&a).collect()))] {
            if !nets.is_empty() {
                r.say(told::CLASS, format!("net class {}", c.name), format!("{what}: {nets}"));
            }
        }
    }
    for c in again.classes.iter().filter(|c| !now.classes.iter().any(|n| n.name == c.name)) {
        r.say(told::CLASS_LEFT, format!("net class {}", c.name), "the KiCad files have it, and it is not here");
    }
}
