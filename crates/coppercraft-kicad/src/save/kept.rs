//! The other check after a save, of the text of the board alone: what was not changed still says all
//! that it said, also where the import does not read it.

use super::compare::Report;
use super::item::Log;
use crate::import::model_or_why;
use crate::sexpr::{Doc, Node, Ref};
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
        let hidden = |n: Option<&Vec<Ref>>| n.into_iter().flatten().filter(|m| !edited.contains("model") || model_or_why(&m.to_node()).is_err()).map(|m| m.raw().to_string()).collect::<Vec<_>>();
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

/// Name what the save changed in `new`, the text of a board that was `old`, besides what `log` says.
pub(super) fn board(old: &str, new: &str, log: &Log, r: &mut Report) -> Result<(), String> {
    if old == new {
        return Ok(());
    }
    let (old, new) = (Doc::parse(old)?, Doc::parse(new)?);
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
