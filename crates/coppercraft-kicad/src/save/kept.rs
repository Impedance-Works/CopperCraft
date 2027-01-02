//! The other check after a save, of the text of the board alone: what was not changed still says all
//! that it said, also where the import does not read it.

use super::compare::Report;
use super::told;
use super::custom::{Custom, names_class, sayable};
use super::item::Log;
use super::rules::Files;
use crate::import::model_or_why_board;
use crate::sexpr::{Doc, Node, Ref};
use coppercraft_model::pcb::Board;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// What a pad or zone can say that the import does not read, so that an edit has to leave it.
const UNREAD: [&str; 11] = ["thermal_gap", "thermal_bridge_width", "thermal_bridge_angle", "thermal_width", "zone_connect", "clearance", "pinfunction", "pintype", "die_length", "die_delay", "teardrops"];

/// What of an object changes when its part is moved or turned over.
const PLACE: [&str; 21] = [
    "at", "layer", "layers", "start", "mid", "end", "center", "pts", "chamfer", "rect_delta", "drill", "primitives", "padstack", "effects", "render_cache", "polygon", "filled_polygon", "size",
    "roundrect_rratio", "chamfer_ratio", "options",
];

/// The objects in a list by their KiCad ids, and the other lists in it by their names. More than one can have an id.
fn held<'a>(n: Ref<'a>) -> (BTreeMap<String, Vec<Ref<'a>>>, BTreeMap<String, Vec<Ref<'a>>>) {
    let (mut ids, mut plain) = (BTreeMap::<String, Vec<Ref>>::new(), BTreeMap::<String, Vec<Ref>>::new());
    for l in n.lists() {
        match l.value("uuid") {
            Some(u) => ids.entry(u.into_owned()).or_default().push(l),
            None if l.head() == "property" => plain.entry(format!("field {}", l.word(0))).or_default().push(l),
            None => plain.entry(l.head().into()).or_default().push(l),
        }
    }
    (ids, plain)
}

/// How an object is told of.
fn called(n: Ref) -> String {
    let at = ["at", "start", "center"].iter().find_map(|h| n.find(h)).or_else(|| n.find("pts").or_else(|| n.find("polygon")?.find("pts"))?.find("xy"));
    match n.head() {
        "footprint" => {
            let field = n.find_all("property").find(|p| p.word(0) == "Reference").map(|p| p.word(1).into_owned());
            field.filter(|f| !f.is_empty()).unwrap_or_else(|| n.word(0).into_owned())
        }
        "pad" => format!("pad {}", n.word(0)),
        "property" => format!("field {}", n.word(0)),
        h => {
            let what = h.trim_start_matches("gr_").trim_start_matches("fp_").replace('_', " ");
            at.map_or(what.clone(), |a| format!("{what} at {}, {} mm", a.word(0), a.word(1)))
        }
    }
}

/// The names of the lists in `a` and `b` that differ, but for those in `skip`.
fn unlike(a: Ref, b: Ref, skip: &[&str]) -> Vec<String> {
    let heads: BTreeSet<&str> = a.lists().chain(b.lists()).map(Ref::head).filter(|h| !skip.contains(h)).collect();
    let all = |n: Ref, h: &str| n.find_all(h).map(Ref::to_node).collect::<Vec<Node>>();
    let words = |n: Ref| n.children().skip(1).filter(|c| !c.is_list()).map(|c| c.raw().to_string()).collect::<Vec<_>>();
    let mut out: Vec<String> = heads.into_iter().filter(|h| all(a, h) != all(b, h)).map(|h| h.replace('_', " ")).collect();
    // The shape of a pad with other shapes on other layers is another one when it is turned over.
    if words(a) != words(b) && !(skip.contains(&"zone_connect") && a.head() == "pad") {
        out.insert(0, "first words".into());
    }
    out
}

/// What of a dimension in a part that was moved differs, but for where it and its text are and which
/// way it lies.
fn moved_dimension(a: Ref, b: Ref) -> Vec<String> {
    let mut out = unlike(a, b, &[&PLACE[..], &["height", "orientation", "gr_text"]].concat());
    match (a.find("gr_text"), b.find("gr_text")) {
        (Some(x), Some(y)) => out.extend(unlike(x, y, &PLACE).into_iter().map(|d| format!("text {d}"))),
        (None, None) => {}
        _ => out.push("gr text".into()),
    }
    out
}

struct Check<'a, 'r, 'f> {
    log: &'a Log,
    r: &'r mut Report<'f>,
}

impl Check<'_, '_, '_> {
    fn say(&mut self, within: &str, object: String, lists: &[String]) {
        if !lists.is_empty() {
            let object = if within.is_empty() { object } else { format!("{within}: {object}") };
            self.r.say(super::told::DAMAGED, object, format!("what it says in the KiCad file was changed by the save and not by you ({}): check it in KiCad, and please report this", lists.join(", ")));
        }
    }

    /// The objects of a board or a part, `moved` when it is a part that has another place.
    fn objects(&mut self, a: &BTreeMap<String, Vec<Ref>>, b: &BTreeMap<String, Vec<Ref>>, within: &str, moved: bool) {
        for (id, old) in a.iter().filter(|(id, _)| !self.log.gone.contains(*id)) {
            let new = b.get(id).map_or(&[][..], |v| v);
            if old.len() > new.len() {
                self.say(within, called(old[0]), &["it is not there any more".into()]);
                continue;
            }
            for (o, n) in old.iter().zip(new) {
                if o.raw() == n.raw() {
                    continue;
                }
                if self.log.changed.contains(id) {
                    let lost = |h: &&&str| o.find(h).is_some_and(|x| n.find(h).is_none_or(|y| x.to_node() != y.to_node()));
                    let turned = moved && o.find("padstack").is_some();
                    let lost: Vec<String> = UNREAD.iter().filter(|_| !turned).filter(lost).map(|h| h.replace('_', " ")).collect();
                    self.say(within, called(*o), &lost);
                    continue;
                }
                match o.head() {
                    "footprint" => self.part(*o, *n, id),
                    "group" | "generated" => self.group(*o, *n),
                    "zone" if within.is_empty() => self.say(within, called(*o), &unlike(*o, *n, &["priority"])),
                    _ if moved && o.find("padstack").is_some() => self.say(within, called(*o), &unlike(*o, *n, &[&PLACE[..], &UNREAD[..]].concat())),
                    "dimension" if moved => self.say(within, called(*o), &moved_dimension(*o, *n)),
                    _ => self.say(within, called(*o), &unlike(*o, *n, if moved { &PLACE } else { &[] })),
                }
            }
        }
    }

    fn group(&mut self, old: Ref, new: Ref) {
        let members = |g: Ref| g.find("members").into_iter().flat_map(|m| m.children().skip(1)).filter_map(|m| m.text()).map(|m| m.into_owned()).collect::<Vec<_>>();
        let kept: Vec<String> = members(old).into_iter().filter(|m| !self.log.gone.contains(m)).collect();
        let mut out = unlike(old, new, &["members"]);
        if kept != members(new) {
            out.push("members".into());
        }
        self.say("", called(old), &out);
    }

    fn part(&mut self, old: Ref, new: Ref, id: &str) {
        let (moved, name) = (self.log.moved.contains(id), called(new));
        let edited: HashSet<&str> = self.log.edited.iter().filter(|(p, _)| p == id).map(|e| &*e.1).collect();
        let ((a, mut x), (b, mut y)) = (held(old), held(new));
        self.objects(&a, &b, &name, moved);
        let mut out = vec![];
        // What of it is no word of ours stays.
        let words = |n: Option<&Vec<Ref>>| n.into_iter().flatten().flat_map(|a| a.children().skip(1)).filter_map(|w| w.text()).filter(|w| !edited.contains(&**w)).map(|w| w.into_owned()).collect::<BTreeSet<_>>();
        if words(x.get("attr")) != words(y.get("attr")) {
            out.push("attr".into());
        }
        let hidden = |n: Option<&Vec<Ref>>| n.into_iter().flatten().filter(|m| !edited.contains("model") || model_or_why_board(&m.to_node()).is_err()).map(|m| m.raw().to_string()).collect::<Vec<_>>();
        if hidden(x.get("model")) != hidden(y.get("model")) {
            out.push("model".into());
        }
        for m in [&mut x, &mut y] {
            m.retain(|h, _| !(matches!(&**h, "attr" | "model") || edited.contains(&**h) || moved && matches!(&**h, "at" | "layer")));
        }
        let raw = |v: Option<&Vec<Ref>>| v.into_iter().flatten().map(|n| n.to_node()).collect::<Vec<Node>>();
        let heads: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
        out.extend(heads.into_iter().filter(|h| raw(x.get(*h)) != raw(y.get(*h))).map(|h| h.replace('_', " ")));
        if old.word(0) != new.word(0) && !edited.contains("name") {
            out.push("name".into());
        }
        self.say("", name, &out);
    }
}

/// Both texts read, if they differ.
pub(super) fn apart(old: &str, new: &str) -> Result<Option<(Doc, Doc)>, String> {
    Ok(if old == new { None } else { Some((Doc::parse(old)?, Doc::parse(new)?)) })
}

/// Name what the save changed in `new`, the text of a board that was `old`, besides what `log` says.
pub(super) fn board(old: &str, new: &str, log: &Log, r: &mut Report) -> Result<(), String> {
    let Some((old, new)) = apart(old, new)? else { return Ok(()) };
    let ((a, x), (b, y)) = (held(old.root()), held(new.root()));
    let mut c = Check { log, r };
    c.objects(&a, &b, "", false);
    let raw = |v: Option<&Vec<Ref>>| v.into_iter().flatten().map(|n| n.raw().to_string()).collect::<Vec<_>>();
    let heads: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
    for h in heads {
        let (mut was, mut now) = (raw(x.get(h)), raw(y.get(h)));
        if was == now {
            continue;
        }
        if h == "layers" {
            // A layer that is used has to be listed, so the list can be longer.
            let rows = |v: Option<&Vec<Ref>>| v.into_iter().flatten().flat_map(|n| n.lists()).map(|n| n.raw().to_string()).collect::<Vec<_>>();
            (was, now) = (rows(x.get(h)), rows(y.get(h)));
            now.truncate(was.len());
        }
        // Teardrops have no ids.
        was.retain(|w| !log.loose.contains(w));
        if was != now {
            c.say("", format!("board {}", h.replace('_', " ")), &["its text".into()]);
        }
    }
    Ok(())
}

/// Name what the save changed in the project's settings besides rules and net classes.
pub(super) fn settings(old: &Files, new: &Files, r: &mut Report) -> Result<(), String> {
    let (Some(a), Some(b)) = (&old.pro, &new.pro) else { return Ok(()) };
    if a == b {
        return Ok(());
    }
    let read = |t: &str| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).map_err(|e| format!("nothing was written: the changed settings could not be read again; please report this: {e}"));
    let (mut a, mut b) = (read(a)?, read(b)?);
    // What a net class says that is no rule here, by its name.
    let classes = |v: &Value| -> BTreeMap<String, Value> {
        v["net_settings"]["classes"].as_array().into_iter().flatten().filter_map(|c| {
            let mut c = c.as_object()?.clone();
            super::settings::CLASS_KEYS.iter().for_each(|k| drop(c.remove(*k)));
            let name = c.remove("name")?;
            Some((name.as_str()?.to_string(), Value::Object(c)))
        }).collect()
    };
    let (x, y) = (classes(&a), classes(&b));
    let added: Vec<&Value> = y.iter().filter(|(k, _)| !x.contains_key(*k)).map(|(_, v)| v).collect();
    // A class that another one takes the place of takes along what it said that a new one does not.
    for (name, class) in x.iter().filter(|(k, _)| !added.is_empty() && !y.contains_key(*k)) {
        let usual = x.get("Default");
        let lost: Vec<String> = class.as_object().into_iter().flatten().filter(|(k, v)| {
            let plain = *k == "priority" || v.as_str() == Some("rgba(0, 0, 0, 0.000)") || usual.and_then(|d| d.get(k.as_str())) == Some(*v);
            !plain && !added.iter().any(|w| w.get(k.as_str()) == Some(*v))
        }).map(|(k, _)| k.replace('_', " ")).collect();
        if !lost.is_empty() {
            r.say(told::CLASS_LOST, format!("net class {name}"), format!("it is not in the KiCad file any more, and what it said there went with it ({}): if you gave it another name, set these for the new class in KiCad (Board Setup > Net Classes)", lost.join(", ")));
        }
    }
    let patterns = |v: &Value| -> Vec<(String, String)> {
        v["net_settings"]["netclass_patterns"].as_array().into_iter().flatten().filter_map(|p| Some((p["netclass"].as_str()?.to_string(), p["pattern"].as_str()?.to_string()))).collect()
    };
    let now = patterns(&b);
    for (class, pattern) in patterns(&a) {
        let many = pattern.contains(['*', '?']) || pattern.starts_with('^');
        if many && (y.contains_key(&class) || !added.is_empty()) && !now.iter().any(|(_, p)| *p == pattern) {
            r.warnings.push(format!("net class {class}: its pattern {pattern} is not in the KiCad file any more, where nets are now put into classes by name: nets added later do not join by it, so add it again in KiCad (Board Setup > Net Classes) if they should"));
        }
    }
    // Of a check a rule here says only whether it is off.
    let level = |v: &Value, k: &str| v["board"]["design_settings"]["rule_severities"][k].as_str().map(str::to_string);
    let checks = &super::settings::written()[1].1;
    let turned = checks.iter().filter_map(|k| Some((k, level(&a, k)?, level(&b, k)))).filter(|(_, x, y)| y.as_ref() != Some(x) && x != "ignore" && y.as_deref() != Some("ignore")).map(|(k, ..)| format!("severity of {k}"));
    let mut lost: Vec<String> = x.iter().filter(|(k, v)| y.get(*k).is_some_and(|w| w != *v)).map(|(k, _)| format!("net class {k}")).chain(turned).collect();
    for v in [&mut a, &mut b] {
        if let Some(n) = v.get_mut("net_settings").and_then(Value::as_object_mut) {
            ["classes", "netclass_patterns", "netclass_assignments"].iter().for_each(|k| drop(n.remove(*k)));
        }
        let design = &mut v["board"]["design_settings"];
        for (list, keys) in super::settings::written() {
            if let Some(n) = design.get_mut(list).and_then(Value::as_object_mut) {
                keys.iter().for_each(|k| drop(n.remove(*k)));
            }
        }
        // Lists that a rule was the first in are new.
        bare(v);
    }
    differ("", &a, &b, &mut lost);
    if !lost.is_empty() {
        r.say(told::DAMAGED, "project settings", format!("what it says in the KiCad file was changed by the save and not by you ({}): check it in KiCad, and please report this", lost.join(", ")));
    }
    Ok(())
}

/// Takes out what is empty.
fn bare(v: &mut Value) {
    if let Value::Object(o) = v {
        o.values_mut().for_each(bare);
        o.retain(|_, v| !v.is_null() && v.as_object().is_none_or(|o| !o.is_empty()));
    }
}

fn differ(at: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys {
                let at = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
                differ(&at, x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null), out);
            }
        }
        _ if a != b => out.push(at.into()),
        _ => {}
    }
}

/// Name what the save changed in the custom rules that is no rule here: comments, and what of a rule is
/// not read. `was` is the board as the old ones were read.
pub(super) fn custom(old: &Files, new: &Files, was: &Board, renamed: &[(String, String)], r: &mut Report) -> Result<(), String> {
    let (Some(a), Some(b)) = (&old.dru, &new.dru) else {
        if old.dru.is_some() {
            r.say(told::DAMAGED, "custom rules", "the file is lost: please report this");
        }
        return Ok(());
    };
    for (old, new) in renamed.iter().filter(|(_, new)| !sayable(new)) {
        let doc = Doc::parse_many(b)?;
        let with: Vec<String> = doc.roots().filter(|l| l.head() == "rule" && names_class(*l, old)).map(|l| l.word(0).into_owned()).collect();
        if !with.is_empty() {
            r.say(told::UNSAYABLE, format!("net class {new}"), format!("KiCad's custom rules cannot hold this name, so they still name {old}, which is no class there now: give the class another name (Design > Classes), and save again"));
        }
        for rule in with {
            r.say(told::UNSAYABLE, format!("rule {rule}"), format!("its condition still names the net class {old}, as KiCad's rules cannot hold the name {new}: it matches nothing there"));
        }
    }
    if a == b {
        return Ok(());
    }
    let mut a = Custom::read(a)?;
    renamed.iter().for_each(|(old, new)| { a.rename(old, new); });
    let a = &a.text();
    let known: BTreeSet<&str> = super::custom::KINDS.iter().filter_map(|k| Some(super::custom::limits(k)?.0)).chain(["hole_clearance"]).collect();
    let left: BTreeSet<String> = Doc::parse_many(b)?.roots().filter(|l| l.head() == "rule").map(|l| l.word(0).into_owned()).collect();
    let said = |t: &str| -> Result<Vec<String>, String> {
        let doc = Doc::parse_many(t)?;
        let mut out: Vec<String> = doc.roots().filter(|l| l.head() != "rule").map(|l| l.raw().to_string()).collect();
        // What is in a rule goes with it when it is deleted.
        let mut between = t.to_string();
        for l in doc.roots().filter(|l| l.head() == "rule").collect::<Vec<_>>().into_iter().rev() {
            let name = l.word(0).to_lowercase();
            if !was.rules.iter().any(|r| r.name().to_lowercase().starts_with(&name)) {
                // Nobody here can have changed a rule that is not read.
                out.push(l.raw().to_string());
            } else if left.contains(&*l.word(0)) {
                out.extend(l.find_all("severity").map(|s| s.raw().to_string()));
                out.extend(l.find_all("constraint").filter(|c| !known.contains(&*c.word(0))).map(|c| c.raw().to_string()).chain(comments(l.raw())));
            }
            between.replace_range(l.range(), "");
        }
        out.extend(comments(&between));
        Ok(out)
    };
    renamed_rules(a, b, was, &known, r)?;
    let mut there = said(b)?;
    let lost: Vec<String> = said(a)?.into_iter().filter(|x| there.iter().position(|y| y == x).map(|i| there.swap_remove(i)).is_none()).collect();
    if !lost.is_empty() {
        r.say(told::DAMAGED, "custom rules", format!("the save took this out, and you did not: {}: put it back in KiCad (Board Setup > Custom Rules), and please report this", lost.iter().take(5).cloned().collect::<Vec<_>>().join("; ")));
    }
    Ok(())
}

/// A rule of another name can be one that was renamed, which is written anew: name what the old one
/// said that no new one of its kind does.
fn renamed_rules(a: &str, b: &str, was: &Board, known: &BTreeSet<&str>, r: &mut Report) -> Result<(), String> {
    let (a, b) = (Doc::parse_many(a)?, Doc::parse_many(b)?);
    let rules = |d: &'_ Doc| d.roots().filter(|l| l.head() == "rule").map(|l| (l.word(0).into_owned(), l.raw().to_string(), l.find_all("constraint").map(|c| c.word(0).into_owned()).collect::<Vec<_>>())).collect::<Vec<_>>();
    let (old, new) = (rules(&a), rules(&b));
    let fresh: Vec<_> = new.iter().filter(|n| !old.iter().any(|o| o.0 == n.0)).collect();
    for l in a.roots().filter(|l| l.head() == "rule") {
        let name = l.word(0).into_owned();
        if new.iter().any(|n| n.0 == name) || !was.rules.iter().any(|r| r.name().to_lowercase().starts_with(&name.to_lowercase())) {
            continue;
        }
        let kinds: Vec<String> = l.find_all("constraint").map(|c| c.word(0).into_owned()).collect();
        let heirs: Vec<_> = fresh.iter().filter(|n| n.2.iter().any(|k| kinds.contains(k))).collect();
        let said = l.find_all("severity").map(|s| s.raw().to_string()).chain(l.find_all("constraint").filter(|c| !known.contains(&*c.word(0))).map(|c| c.raw().to_string())).chain(comments(l.raw()));
        let lost: Vec<String> = said.filter(|x| !heirs.iter().any(|n| n.1.contains(x.as_str()))).collect();
        if !heirs.is_empty() && !lost.is_empty() {
            r.say(told::RULE_LOST, format!("rule {name}"), format!("it is not in the KiCad file any more, and this went with it: {}: if you gave it another name, put that into the new rule in KiCad (Board Setup > Custom Rules)", lost.join("; ")));
        }
    }
    Ok(())
}

/// The comments of a custom rules file.
fn comments(t: &str) -> Vec<String> {
    t.lines().filter_map(|l| {
        let mut quoted = false;
        let at = l.char_indices().find(|(_, c)| { quoted ^= *c == '"'; *c == '#' && !quoted })?.0;
        Some(l[at..].trim_end().to_string())
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexpr::Doc;

    #[test]
    fn a_moved_dimension_keeps_all_but_its_place() {
        let text = |height: i32, turn: i32, at: &str, words: &str, arrow: f64| {
            format!("(dimension (type orthogonal) (layer \"F.SilkS\") (uuid \"d\") (pts (xy 0 0) (xy {height} 0)) (height {height}) (orientation {turn}) (gr_text \"{words}\" (at {at}) (layer \"F.SilkS\") (uuid \"d\")) (style (arrow_length {arrow})))")
        };
        let was = text(3, 0, "1 2 0", "5 mm", 1.27);
        let differs = |now: String| {
            let (a, b) = (Doc::parse(&was).unwrap(), Doc::parse(&now).unwrap());
            moved_dimension(a.root(), b.root())
        };
        assert!(differs(text(-4, 1, "7 8 90", "5 mm", 1.27)).is_empty());
        assert!(!differs(text(-4, 1, "7 8 90", "6 mm", 1.27)).is_empty());
        assert!(!differs(text(-4, 1, "7 8 90", "5 mm", 2.0)).is_empty());
    }
}
