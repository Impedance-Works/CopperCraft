//! A three-way merge of Coppercraft text files that works on objects, not lines: every line is
//! one object with a stable key (its Id, its name, or its place among objects of its kind), so
//! two people editing neighbouring objects merge cleanly. It conflicts only when one object was
//! changed differently on both sides, or changed on one and deleted on the other. The nets of a
//! board, which are known by their place in the file, are matched by name first.
//!
//! Git runs it as a merge driver (`coppercraft-cli merge-driver %O %A %B`, set up by [`init`]).
//!
//! [`init`]: crate::init

use super::{library, nets};
use coppercraft_model::StoredVariant;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The result of a merge: the text, and what conflicted (empty when clean). A conflicted text
/// carries git-style markers around each disputed line.
pub struct Merged {
    pub text: String,
    pub conflicts: Vec<String>,
    /// The object each conflict is about, where it is one with an id.
    pub ids: Vec<Option<u64>>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum Key {
    Header,
    Id(String, u64),
    /// The object `u64`'s pad: a part has one `stripped` line for each.
    Pad(String, u64, Option<String>),
    /// What the keepout `u64` of a part's footprint keeps out: the part's id follows. Parts share
    /// footprint ids, so the id alone is not one line.
    Kept(u64, u64),
    /// By name, and how many of that name were before it.
    Name(String, String, usize),
    Nth(String, usize),
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Key::Header => write!(f, "the header"),
            Key::Id(k, id) => write!(f, "{k} {id}"),
            Key::Pad(k, id, None) => write!(f, "{k} {id}"),
            Key::Pad(k, id, Some(p)) => write!(f, "{k} {id} pad {p}"),
            Key::Kept(id, part) => write!(f, "keepout_kinds {id} of part {part}"),
            Key::Name(k, n, 0) => write!(f, "{k} {n}"),
            Key::Name(k, n, i) => write!(f, "{k} {n} #{}", i + 1),
            Key::Nth(k, i) => write!(f, "{k} #{}", i + 1),
        }
    }
}

/// The lines of a file by key, in file order.
fn keyed(text: &str) -> Vec<(Key, String)> {
    let mut nth: BTreeMap<String, usize> = BTreeMap::new();
    let mut named_before: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut out = vec![];
    for (i, line) in text.lines().filter(|l| !l.trim().is_empty()).enumerate() {
        if i == 0 {
            out.push((Key::Header, line.to_string()));
            continue;
        }
        let key = match serde_json::from_str::<serde_json::Value>(line) {
            Ok(serde_json::Value::Object(m)) if m.len() == 1 => {
                let (kind, v) = m.into_iter().next().unwrap_or_default();
                let named = |v: &serde_json::Value| match v {
                    serde_json::Value::Object(o) => o.get("name").or_else(|| o.get("path")).and_then(|n| n.as_str()).map(str::to_string),
                    serde_json::Value::Array(a) => a.iter().filter_map(|s| s.as_str()).find_map(|s| s.strip_prefix("NAME=")).map(str::to_string),
                    _ => None,
                };
                match (v.get("id").and_then(|i| i.as_u64()), named(&v)) {
                    (Some(id), _) if kind == "keepout_kinds" && v["owner"]["component"].is_u64() => Key::Kept(id, v["owner"]["component"].as_u64().unwrap_or_default()),
                    (Some(id), _) if kind == "stripped" => Key::Pad(kind, id, v.get("pad").and_then(|p| p.as_str()).map(str::to_string)),
                    (Some(id), _) => Key::Id(kind, id),
                    // Nets are numbered by their place (see [`nets`]): keep them positional.
                    (None, Some(n)) if kind != "net" => {
                        let at = named_before.entry((kind.clone(), n.clone())).or_default();
                        *at += 1;
                        Key::Name(kind, n, *at - 1)
                    }
                    _ => {
                        let n = nth.entry(kind.clone()).or_default();
                        *n += 1;
                        Key::Nth(kind, *n - 1)
                    }
                }
            }
            _ => {
                let n = nth.entry(String::new()).or_default();
                *n += 1;
                Key::Nth(String::new(), *n - 1)
            }
        };
        out.push((key, line.to_string()));
    }
    out
}

/// The layer stack that only one side changed is that side's in all three, as the order of the
/// layers counts and [`order`] has that of the base.
fn one_stack(texts: [&mut Vec<(Key, String)>; 3]) {
    let layer = |l: &(Key, String)| matches!(&l.0, Key::Name(kind, ..) if kind == "stack");
    let [o, a, b] = texts.each_ref().map(|t| t.iter().filter(|l| layer(l)).cloned().collect::<Vec<_>>());
    let one = if a == o { b } else if b == o { a } else { return };
    for t in texts {
        let at = t.iter().position(layer).unwrap_or(t.len().min(1));
        t.retain(|l| !layer(l));
        t.splice(at..at, one.iter().cloned());
    }
}

/// Merge order: the base's order, with our new lines and then theirs after the base line they
/// follow. The caller re-sorts canonically when the file allows it.
fn order(o: &[(Key, String)], a: &[(Key, String)], b: &[(Key, String)]) -> Vec<Key> {
    let old: HashSet<&Key> = o.iter().map(|(k, _)| k).collect();
    let mut seen = HashSet::new();
    let mut new: HashMap<Option<&Key>, Vec<&Key>> = HashMap::new();
    for side in [a, b] {
        let mut after = None;
        for (k, _) in side {
            if old.contains(k) {
                after = Some(k);
            } else if seen.insert(k) {
                new.entry(after).or_default().push(k);
            }
        }
    }
    let places = std::iter::once(None).chain(o.iter().map(|(k, _)| Some(k)));
    places.flat_map(|k| k.into_iter().chain(new.remove(&k).unwrap_or_default())).cloned().collect()
}

/// The `next_id` of a project header, and the header without it, for comparing.
fn split_next_id(line: &str) -> (Option<u64>, Option<serde_json::Value>) {
    let mut v: serde_json::Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => return (None, None),
    };
    let n = v.as_object_mut().and_then(|o| o.remove("next_id")).and_then(|n| n.as_u64());
    (n, Some(v))
}

/// Give the headers of all three texts the higher format number of the two sides. The number
/// follows from what the file holds, so it is no edit to conflict over, and the merged text can
/// hold what either side needs the higher one for. The next save sets it anew.
fn level_formats(texts: [&mut [(Key, String)]; 3]) {
    let tag = |t: &[(Key, String)]| -> Option<(u32, String)> {
        let head = &t.iter().find(|(k, _)| *k == Key::Header)?.1;
        let tag = serde_json::from_str::<serde_json::Value>(head).ok()?["format"].as_str()?.to_string();
        Some((tag.split_once(' ')?.1.parse().ok()?, tag))
    };
    let Some((_, high)) = tag(texts[1]).max(tag(texts[2])) else { return };
    for t in texts {
        let Some((_, was)) = tag(t) else { continue };
        if let Some((_, head)) = t.iter_mut().find(|(k, _)| *k == Key::Header) {
            *head = head.replacen(&format!("\"format\":\"{was}\""), &format!("\"format\":\"{high}\""), 1);
        }
    }
}

/// Headers merge like lines, except a project's `next_id` takes the larger of the two.
fn merge_header(o: Option<&String>, a: &str, b: &str) -> Option<String> {
    let (na, va) = split_next_id(a);
    let (nb, vb) = split_next_id(b);
    let vo = o.map(|o| split_next_id(o).1);
    let (Some(na), Some(nb)) = (na, nb) else { return None };
    let winner = if va == vb || vo.as_ref() == Some(&vb) {
        a
    } else if vo.as_ref() == Some(&va) {
        b
    } else {
        return None;
    };
    let wn = if winner == a { na } else { nb };
    Some(winner.replacen(&format!("\"next_id\":{wn}"), &format!("\"next_id\":{}", na.max(nb)), 1))
}

/// Kinds that share one set of ids in a file: a union, a tuning pattern or a stripped pad names any of the first
/// lot by id alone. A new 3D model is left out, because a merge of the project file cannot tell
/// the boards that use it: two with one id conflict, whichever side is preferred.
fn ids_of(kind: &str) -> Option<u8> {
    match kind {
        "item" | "component" | "array" | "room" | "union" | "tuning" | "table" | "shelved" => Some(0),
        "sheet" | "board" => Some(1),
        _ => None,
    }
}

/// `line` with another id. Every line we write has the id first.
fn with_id(kind: &str, id: u64, fresh: u64, line: &str) -> String {
    if let Some(rest) = line.strip_prefix(&format!("{{\"{kind}\":{{\"id\":{id}")).filter(|r| !r.starts_with(|c: char| c.is_ascii_digit())) {
        return format!("{{\"{kind}\":{{\"id\":{fresh}{rest}");
    }
    let mut v: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
    v[kind]["id"] = fresh.into();
    v.to_string()
}

/// A sheet item's line that also says which id it had: a board part linked to it may be in a file
/// this merge does not see, and opening the project looks that link up again.
fn with_was(id: u64, line: &str) -> String {
    let (head, mut was) = match line.rsplit_once(",\"was\":[") {
        Some((head, was)) => (head, was.trim_end_matches(['}', ']']).to_string() + ","),
        None => (line.strip_suffix("}}").unwrap_or(line), String::new()),
    };
    was.push_str(&id.to_string());
    format!("{head},\"was\":[{was}]}}}}")
}

/// Objects both sides added under one id: theirs get new ids, and so does what refers to them,
/// so both are kept.
fn renumber(o: &[(Key, String)], a: &[(Key, String)], b: Vec<(Key, String)>) -> Vec<(Key, String)> {
    let id_of = |k: &Key| if let Key::Id(kind, id) = k { ids_of(kind).map(|s| (s, *id)) } else { None };
    let old: BTreeSet<(u8, u64)> = o.iter().filter_map(|(k, _)| id_of(k)).collect();
    let new: BTreeMap<(u8, u64), &(Key, String)> = a.iter().filter_map(|l| Some((id_of(&l.0).filter(|i| !old.contains(i))?, l))).collect();
    let next = [o, a, &b].iter().filter_map(|v| split_next_id(&v.first()?.1).0).max().unwrap_or(0);
    let last = [o, a, &b].iter().flat_map(|v| v.iter()).filter_map(|(k, _)| if let Key::Id(_, i) = k { Some(*i) } else { None }).max().unwrap_or(0);
    // A new sheet or board stays clear of the ids in the other files too: the project counts them.
    let mut fresh = [last + 1, next.max(last + 1)];
    let mut to: BTreeMap<(u8, u64), u64> = BTreeMap::new();
    for l in &b {
        if let Some(i) = id_of(&l.0) && new.get(&i).is_some_and(|x| *x != l) {
            let free = &mut fresh[usize::from(i.0)];
            to.insert(i, *free);
            *free += 1;
        }
    }
    // A channel's part links to a drawn part's id: where both sides have the same link, theirs is
    // not known, and the part is found by its designator.
    let sheet = a.first().is_some_and(|(_, l)| l.contains("\"format\":\"ccsch "));
    let link = |l: &str| l.split_once("\"unique_id\":\"channel:").and_then(|(_, r)| r.split('"').next()).map(str::to_string);
    let is_part = |k: &Key| matches!(k, Key::Id(kind, _) if kind == "component");
    let taken: BTreeMap<String, &String> = new.values().filter(|l| is_part(&l.0)).filter_map(|l| Some((link(&l.1)?, &l.1))).collect();
    b.into_iter().map(|(k, mut line)| {
        if is_part(&k) && id_of(&k).is_some_and(|i| !old.contains(&i))
            && let Some(t) = link(&line)
            && taken.get(&t).is_some_and(|l| **l != line)
        {
            line = line.replacen(&format!("\"unique_id\":\"channel:{t}\""), "\"unique_id\":\"\"", 1);
        }
        match k {
            Key::Kept(id, part) if to.contains_key(&(0, part)) => {
                let fresh = to[&(0, part)];
                let line = line.replacen(&format!("{{\"component\":{part}}}"), &format!("{{\"component\":{fresh}}}"), 1);
                (Key::Kept(id, fresh), line)
            }
            Key::Pad(kind, id, pad) if to.contains_key(&(0, id)) => {
                let fresh = to[&(0, id)];
                let line = with_id(&kind, id, fresh, &line);
                (Key::Pad(kind, fresh, pad), line)
            }
            Key::Id(kind, id) => {
                if matches!(kind.as_str(), "union" | "tuning") && !to.is_empty() {
                    line = with_members(&line, |m| to.get(&(0, m)).copied());
                }
                // The line that says more of a keepout or a track has its id.
                let space = if kind == "keepout_kinds" || kind == "own_settings" || kind == "locked" { Some(0) } else { ids_of(&kind) };
                match space.and_then(|s| to.get(&(s, id))) {
                    Some(fresh) => {
                        let line = with_id(&kind, id, *fresh, &line);
                        let line = if sheet { with_was(id, &line) } else { line };
                        (Key::Id(kind, *fresh), line)
                    }
                    None => (Key::Id(kind, id), line),
                }
            }
            Key::Header if !to.is_empty() => (Key::Header, with_held(line, |i| to.get(&(0, i)).copied())),
            k => (k, line),
        }
    }).collect()
}

/// New board parts without the schematic part they say they are. That is an item id on a sheet,
/// which is merged on its own and may give the id to another part; opening the project finds the
/// part by its designator instead.
fn unlink_new_parts(o: &[(Key, String)], side: &mut [(Key, String)]) {
    let old: BTreeSet<&Key> = o.iter().map(|(k, _)| k).collect();
    for (_, line) in side.iter_mut().filter(|(k, _)| matches!(k, Key::Id(kind, _) if kind == "component") && !old.contains(k)) {
        // The last field of a component's line.
        if let Some(at) = line.rfind(",\"part\":\"").filter(|at| line[at + 9..].trim_end_matches('}').matches('"').count() == 1) {
            line.replace_range(at.., "}}");
        }
    }
}

/// Variant entries about parts drawn since the base go by name: both sides handed out the ids from
/// the base's next one, so one can be another part once the sheets are merged.
fn name_new_variant_parts(o: &[(Key, String)], a: &mut [(Key, String)], b: &mut [(Key, String)]) {
    let next = |v: &[(Key, String)]| v.first().and_then(|l| split_next_id(&l.1).0);
    let (Some(from), Some(na), Some(nb)) = (next(o), next(a), next(b)) else { return };
    let both = from..na.min(nb);
    for (_, line) in a.iter_mut().chain(b).filter(|(k, _)| matches!(k, Key::Name(kind, ..) if kind == "variant")) {
        let Ok(mut m) = serde_json::from_str::<BTreeMap<String, StoredVariant>>(line) else { continue };
        let was = m.clone();
        m.values_mut().for_each(|v| v.by_name(|id| both.contains(&id)));
        if m != was && let Ok(new) = serde_json::to_string(&m) {
            *line = new;
        }
    }
}

/// A union's or tuning pattern's line with new ids for its members; the same line when none of them has one.
fn with_members(line: &str, to: impl Fn(u64) -> Option<u64>) -> String {
    let mut v: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
    let mut any = false;
    let mut follow = |of: &mut serde_json::Value| {
        for m in of.get_mut("members").and_then(|m| m.as_array_mut()).into_iter().flatten() {
            if let Some(new) = m.as_u64().and_then(&to) {
                (*m, any) = (new.into(), true);
            }
        }
    };
    if let Some(u) = v.get_mut("union") {
        follow(u);
    }
    v.get_mut("tuning").and_then(|t| t.get_mut("lanes")).and_then(|l| l.as_array_mut()).into_iter().flatten().for_each(&mut follow);
    if any { v.to_string() } else { line.to_string() }
}

/// A sheet's header with new ids for the objects it has from a device sheet's file; the same line
/// when none of them has one.
fn with_held(line: String, to: impl Fn(u64) -> Option<u64>) -> String {
    let mut v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
    let Some(held) = v.get_mut("device_items").and_then(|h| h.as_object_mut()) else { return line };
    let fresh = |k: &String| to(k.parse().ok()?).map(|n| n.to_string());
    if !held.keys().any(|k| fresh(k).is_some()) {
        return line;
    }
    *held = std::mem::take(held).into_iter().map(|(k, d)| (fresh(&k).unwrap_or(k), d)).collect();
    v.to_string()
}

/// Sheets and boards both sides added at one path are one file: they meet in one line, whatever
/// ids they were given.
fn by_path(o: &[(Key, String)], a: &[(Key, String)], b: &mut [(Key, String)]) {
    let path = |k: &Key, l: &str| match k {
        Key::Id(kind, _) if ids_of(kind) == Some(1) => serde_json::from_str::<serde_json::Value>(l).ok()?[kind]["path"].as_str().map(|p| (kind.clone(), p.to_string())),
        _ => None,
    };
    let old: BTreeSet<&Key> = o.iter().map(|(k, _)| k).collect();
    let ours: BTreeMap<_, &Key> = a.iter().filter(|(k, _)| !old.contains(k)).filter_map(|(k, l)| Some((path(k, l)?, k))).collect();
    for (k, l) in b.iter_mut().filter(|(k, _)| !old.contains(k)) {
        if let Some(same) = path(k, l).and_then(|p| ours.get(&p)) {
            *k = (*same).clone();
        }
    }
}

/// Merge `ours` and `theirs`, both changed from `base`.
pub fn merge(base: &str, ours: &str, theirs: &str) -> Merged {
    merge_prefer(base, ours, theirs, None)
}

/// [`merge`], settling every conflict with one side when `prefer` is "ours" or "theirs".
///
/// A file each side added on its own is not merged, whatever is preferred: it can hold two
/// different sheets that only share a file name, and mixing them or dropping one loses work.
pub fn merge_prefer(base: &str, ours: &str, theirs: &str, prefer: Option<&str>) -> Merged {
    if ours == theirs {
        return Merged { text: ours.to_string(), conflicts: vec![], ids: vec![] };
    }
    if [base, ours, theirs].into_iter().any(library::is_library) {
        return library::merge(base, ours, theirs, prefer);
    }
    // The first change orders on two branches: every one has its own id, so both are kept.
    let orders = |t: &str| t.starts_with("{\"format\":\"cceco ");
    if base.trim().is_empty() && orders(ours) && orders(theirs) {
        return merge_lines("", ours, theirs, prefer, "");
    }
    if base.trim().is_empty() {
        return Merged { text: ours.to_string(), conflicts: vec!["both sides added a file of this name with different contents: on one branch rename its file (`git mv`) and the path to it in the .ccprj, commit that, then merge again".into()], ids: vec![None] };
    }
    match nets::share(base, ours, theirs, prefer) {
        Ok(Some(s)) => {
            let mut m = merge_lines(&s.base, &s.ours, &s.theirs, prefer, &s.lines);
            m.conflicts.splice(0..0, s.conflicts.iter().cloned());
            m.ids.splice(0..0, s.conflicts.iter().map(|_| None));
            if m.conflicts.is_empty() {
                m.text = s.settle(m.text);
            }
            m
        }
        Ok(None) => merge_lines(base, ours, theirs, prefer, ""),
        // Guessing which net a number means would join the wrong copper.
        Err(e) => unread(ours, theirs, format!("the board's nets were changed and the file cannot be read to match them by name ({e})")),
    }
}

/// Both files whole between conflict markers, as they cannot be merged.
pub(super) fn unread(ours: &str, theirs: &str, why: String) -> Merged {
    let end = |t: &str| if t.is_empty() || t.ends_with('\n') { t.to_string() } else { format!("{t}\n") };
    Merged { text: format!("<<<<<<< ours\n{}=======\n{}>>>>>>> theirs\n", end(ours), end(theirs)), conflicts: vec![why], ids: vec![None] }
}

/// Merge line by line; `after_header` goes in as it is after the first line.
fn merge_lines(base: &str, ours: &str, theirs: &str, prefer: Option<&str>, after_header: &str) -> Merged {
    let (mut o, mut a, mut b) = (keyed(base), keyed(ours), keyed(theirs));
    level_formats([&mut o, &mut a, &mut b]);
    one_stack([&mut o, &mut a, &mut b]);
    unlink_new_parts(&o, &mut a);
    unlink_new_parts(&o, &mut b);
    name_new_variant_parts(&o, &mut a, &mut b);
    let map = |v: &[(Key, String)]| v.iter().cloned().collect::<BTreeMap<Key, String>>();
    let (mo, ma) = (map(&o), map(&a));
    let mut b = renumber(&o, &a, b);
    by_path(&o, &a, &mut b);
    let mb = map(&b);

    let mut text = String::new();
    let (mut conflicts, mut ids) = (vec![], vec![]);
    let mut after_header = Some(after_header);
    for k in order(&o, &a, &b) {
        if k != Key::Header {
            text.push_str(after_header.take().unwrap_or_default());
        }
        let (lo, la, lb) = (mo.get(&k), ma.get(&k), mb.get(&k));
        let pick = if la == lb {
            la
        } else if la == lo {
            lb
        } else if lb == lo {
            la
        } else if let (Key::Header, Some(x), Some(y)) = (&k, la, lb) {
            if let Some(h) = merge_header(lo, x, y) {
                text.push_str(&h);
                text.push('\n');
                continue;
            }
            if let Some(p) = prefer {
                text.push_str(if p == "theirs" { y } else { x });
                text.push('\n');
                continue;
            }
            conflict(&k, la, lb, &mut text, &mut conflicts);
            ids.push(None);
            continue;
        } else if let (Key::Id(kind, id), Some(x), Some(y)) = (&k, la, lb) && kind == "model" {
            mark(la, lb, &mut text);
            let name = |l: &str| serde_json::from_str::<serde_json::Value>(l).ok().and_then(|v| v["model"]["name"].as_str().map(str::to_string)).unwrap_or_default();
            // Boards name a model by id alone: keeping one side's would put it on the other's parts.
            conflicts.push(format!("the 3D models {} (ours) and {} (theirs) both have id {id}, and keeping one would show it on the other's parts: on one branch change that id to an unused number in the .ccprj and in each \"model\":{id} of its .ccpcb, commit that, then merge again", name(x), name(y)));
            ids.push(Some(*id));
            continue;
        } else if let Some(p) = prefer {
            if p == "theirs" { lb } else { la }
        } else {
            conflict(&k, la, lb, &mut text, &mut conflicts);
            ids.push(if let Key::Id(_, id) | Key::Pad(_, id, _) | Key::Kept(id, _) = &k { Some(*id) } else { None });
            continue;
        };
        if let Some(line) = pick {
            text.push_str(line);
            text.push('\n');
        }
    }
    text.push_str(after_header.take().unwrap_or_default());
    Merged { text, conflicts, ids }
}

/// What two sides did that conflict, from which of them still have the object.
pub(super) fn how(ours: bool, theirs: bool) -> &'static str {
    match (ours, theirs) {
        (false, _) => "deleted on our side and changed on theirs",
        (_, false) => "changed on our side and deleted on theirs",
        _ => "changed differently on both sides",
    }
}

fn conflict(k: &Key, a: Option<&String>, b: Option<&String>, text: &mut String, conflicts: &mut Vec<String>) {
    let what = how(a.is_some(), b.is_some());
    // Name the part when the line has a designator: "component 12 (R1)".
    let des = [a, b].into_iter().flatten().find_map(|l| l.split("\"designator\":\"").nth(1).and_then(|r| r.split('"').next()).map(str::to_string));
    conflicts.push(match des {
        Some(d) => format!("{k} ({d}) was {what}"),
        None => format!("{k} was {what}"),
    });
    mark(a, b, text);
}

/// Both sides' lines between conflict markers.
pub(super) fn mark(a: Option<&String>, b: Option<&String>, text: &mut String) {
    text.push_str("<<<<<<< ours\n");
    if let Some(a) = a {
        text.push_str(a);
        text.push('\n');
    }
    text.push_str("=======\n");
    if let Some(b) = b {
        text.push_str(b);
        text.push('\n');
    }
    text.push_str(">>>>>>> theirs\n");
}

/// Run as git's merge driver: merge `ours` in place. A clean merge of a sheet or board is
/// written in canonical order. Returns the conflicts, empty when clean.
pub fn merge_files(base: &std::path::Path, ours: &std::path::Path, theirs: &std::path::Path) -> std::io::Result<Vec<String>> {
    let read = |p: &std::path::Path| std::fs::read_to_string(p);
    // vcs.pull {"prefer": ...} passes its choice through git to this driver.
    let prefer = std::env::var("COPPERCRAFT_MERGE_PREFER").ok().filter(|p| p == "ours" || p == "theirs");
    let m = merge_prefer(&read(base)?, &read(ours)?, &read(theirs)?, prefer.as_deref());
    let text = if m.conflicts.is_empty() { coppercraft_model::file::canonical(&m.text).unwrap_or(m.text) } else { m.text };
    std::fs::write(ours, text)?;
    Ok(m.conflicts)
}
