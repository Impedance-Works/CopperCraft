//! Design variants in the .PrjPcb: a `[ProjectVariantN]` section each, with a line for each part
//! that it changes, and a line for each parameter that is another. Altium gives a parameter to
//! the part whose line is the last above it, whatever `ParamDesignator` says, and reads none after
//! their count. So each goes right after the line of its own part, `Kind=0` for one that stays
//! fitted, and the count after all of them. One without such a line would land on another part.
//! Only the lines of parts that changed are touched, so what Altium keeps beside them stays.

use coppercraft_connect::channels;
use coppercraft_connect::variants::{Index, Target};
use coppercraft_model::impedance::profile_guid;
use coppercraft_model::sch::{Kind, Sheet};
use coppercraft_model::{Project, Shared, StoredVariant, Variant, designator_key};
use std::collections::{BTreeMap, BTreeSet};

/// What a variant does to one part.
#[derive(Debug, Clone, PartialEq, Default)]
struct Part {
    designator: String,
    off: bool,
    /// Flags the .PrjPcb cannot say.
    not_in_bom: bool,
    not_in_pos_files: bool,
    not_on_board: bool,
    /// Name and value, the alternate part's (`LibReference`) not among them.
    params: Vec<(String, String)>,
    alternate: String,
}

/// A variant by part: the id path of each part it says something about, or its designator when it
/// has no path.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Built {
    name: String,
    parts: BTreeMap<String, Part>,
}

/// `project` with the parts as `sheets`, read from the original again, call them, and those that
/// were deleted since back in their place: the design that the original's variants are about.
pub fn original(project: &Project, sheets: &[Shared<Sheet>]) -> Project {
    let mut p = project.clone();
    // The name now and the name then of each drawn part, by its id.
    let mut names: BTreeMap<String, (String, String)> = BTreeMap::new();
    for old in sheets {
        let Some(at) = p.sheets.iter().position(|s| s.file.eq_ignore_ascii_case(&old.file)) else { continue };
        // A part drawn since can have the name of one that was deleted.
        p.sheets[at].items.retain(|i| !matches!(i.kind, Kind::Component(_)) || i.origin.is_some() && old.items.iter().any(|w| w.origin == i.origin));
        for was in &old.items {
            let Kind::Component(w) = &was.kind else { continue };
            let twin = p.sheets[at].items.iter().position(|i| i.origin.is_some() && i.origin == was.origin && matches!(i.kind, Kind::Component(_)));
            let mut item = twin.map_or_else(|| (**was).clone(), |k| (*p.sheets[at].items[k]).clone());
            match (&mut item.kind, twin) {
                (Kind::Component(c), Some(k)) if c.designator != w.designator => {
                    names.insert(item.id.0.to_string(), (c.designator.clone(), w.designator.clone()));
                    c.designator.clone_from(&w.designator);
                    p.sheets[at].items[k] = item.into();
                }
                (_, None) => {
                    item.id = p.new_id();
                    p.sheets[at].items.push(item.into());
                }
                _ => {}
            }
        }
    }
    for c in p.boards.iter_mut().flat_map(|b| &mut b.components) {
        // `R1_A` is R1 in channel A. A board that was not updated since has the old name still.
        let old = names.get(c.part.rsplit('/').next().unwrap_or_default()).and_then(|(now, was)| {
            let rest = c.designator.strip_prefix(now.as_str()).filter(|r| !r.starts_with(|d: char| d.is_ascii_digit()))?;
            Some(format!("{was}{rest}"))
        });
        if let Some(old) = old {
            c.designator = old;
        }
    }
    p
}

/// The variants `of` as they apply to the parts of `project`. `path` finds the Altium id path of
/// a part by its key and the unique id it has on the board.
pub fn build(project: &Project, of: &[StoredVariant], path: impl Fn(&str, &str) -> Option<String>) -> Vec<Built> {
    let design = channels::parts(project);
    let index = Index::new(&design);
    // An alternate part that a variant fits has the variant's name after its path.
    let id = |t: &Target, own: &str| path(t.key, own.split('@').next().unwrap_or_default()).unwrap_or_else(|| t.name.to_string());
    of.iter()
        .map(|v| {
            let mut out = Built { name: v.name.clone(), parts: BTreeMap::new() };
            let mut add = |seen: &Variant, t: Target, id: String| {
                let name = t.name;
                let has = |list: &[String]| list.iter().any(|d| d == name);
                let mut p = Part { designator: name.into(), off: has(&seen.not_fitted), not_in_bom: has(&seen.not_in_bom), not_in_pos_files: has(&seen.not_in_pos_files), not_on_board: has(&seen.not_on_board), ..Default::default() };
                for (_, q) in seen.overrides.iter().filter(|(d, _)| d == name) {
                    if q.name == "LibReference" { p.alternate.clone_from(&q.value) } else { p.params.push((q.name.clone(), q.value.clone())) }
                }
                p.params.sort();
                if p.off || p.not_in_bom || p.not_in_pos_files || p.not_on_board || !p.params.is_empty() || !p.alternate.is_empty() {
                    // Two parts of a repeated sheet can share a path: the second goes by its name.
                    let id = if out.parts.get(&id).is_some_and(|q| q.designator != p.designator) { t.name.to_string() } else { id };
                    out.parts.entry(id).or_insert(p);
                }
            };
            // A part in several channels is a board part for each, with a name and a path of its own.
            let mut placed = BTreeSet::new();
            for b in &project.boards {
                let seen = index.view(project, v, Some(b));
                for c in &b.components {
                    placed.insert(index.part_of(&c.part).to_string());
                    let t = Target { name: &c.designator, key: &c.part, id: Some(c.id) };
                    add(&seen, t, id(&t, &c.unique_id));
                }
            }
            let seen = index.view(project, v, None);
            for (name, key) in index.parts().filter(|(_, k)| !placed.contains(*k)) {
                let t = Target { name, key, id: None };
                add(&seen, t, id(&t, ""));
            }
            out
        })
        .collect()
}

/// The fields of a line, `Designator=R1|Kind=1`.
pub(crate) fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split('|').filter_map(|f| f.split_once('=')).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v)
}

/// `line` with field `name` set to `value`, every other field kept.
fn with(line: &str, name: &str, value: &str) -> String {
    let set = |f: &str| f.split_once('=').is_some_and(|(k, _)| k.eq_ignore_ascii_case(name)).then(|| format!("{name}={value}"));
    let mut out: Vec<String> = line.split('|').map(|f| set(f).unwrap_or_else(|| f.to_string())).collect();
    if field(line, name).is_none() {
        out.push(format!("{name}={value}"));
    }
    out.join("|")
}

/// `line` without what it says of the alternate part's library, which is of the one before.
fn unlinked(line: &str) -> String {
    line.split('|').filter(|f| !f.starts_with("AltLibLink_")).collect::<Vec<_>>().join("|")
}

/// Whether `line` is of the part `id`, called `name`.
fn is_of(line: &str, id: &str, name: &str) -> bool {
    let named = field(line, "Designator") == Some(name);
    field(line, "UniqueId").filter(|u| !u.is_empty()).map_or(named, |u| u == id || !id.starts_with('\\') && named)
}

/// The number of a key such as `Variation12`.
pub(crate) fn number(key: &str, prefix: &str) -> Option<usize> {
    key.strip_prefix(prefix)?.parse().ok()
}

/// `text` without its lines `gone` (counted from 0), which are of parts and their parameters: the
/// others of their variant are numbered and counted again, and every other byte stays.
pub(crate) fn without(text: &str, gone: &BTreeSet<usize>) -> String {
    let lists = ["Variation", "ParamVariation", "ParamDesignator"];
    // The section of each line, and the list it is in.
    let mut of: Vec<(usize, Option<&str>)> = vec![];
    for l in text.split_inclusive('\n') {
        let section = of.last().map_or(0, |o| o.0) + usize::from(l.starts_with('['));
        let key = l.split('=').next().unwrap_or_default();
        of.push((section, lists.into_iter().find(|p| number(key, p).is_some() || key.strip_suffix("Count") == Some(p))));
    }
    let less = |k: usize, before: usize| gone.range(..before).filter(|g| of[**g] == of[k]).count();
    let mut out = String::with_capacity(text.len());
    for (k, l) in text.split_inclusive('\n').enumerate().filter(|(k, _)| !gone.contains(k)) {
        let new = l.split_once('=').and_then(|(key, value)| {
            let list = of[k].1?;
            if key.ends_with("Count") {
                let end = &value[value.trim_end().len()..];
                return Some(format!("{key}={}{end}", value.trim().parse::<usize>().ok()?.saturating_sub(less(k, usize::MAX))));
            }
            Some(format!("{list}{}={value}", number(key, list)?.saturating_sub(less(k, k))))
        });
        out.push_str(new.as_deref().unwrap_or(l));
    }
    out
}

/// A variant's section, its lines by what they are for.
#[derive(Default)]
struct Section {
    /// Every line that is not one of the others, and where the parts and the parameters go.
    head: Vec<String>,
    parts: Vec<Line>,
    params: Vec<Line>,
}

/// A line about a part.
#[derive(Default)]
struct Line {
    text: String,
    /// The designator beside a parameter's line.
    of: Option<String>,
    /// It says what it should now: a part that takes the name of another must not find that one's.
    done: bool,
    /// Which line of a part it is, and for a parameter the one it is after, when that is its own.
    /// 0 for a new one.
    nth: usize,
}

impl Section {
    fn read(lines: &[String]) -> Section {
        let mut s = Section::default();
        let mut of: BTreeMap<usize, String> = BTreeMap::new();
        let mut params = vec![];
        for l in lines {
            let (key, value) = l.split_once('=').unwrap_or((l, ""));
            if let Some(n) = number(key, "ParamDesignator") {
                of.insert(n, value.into());
            } else if let Some(n) = number(key, "ParamVariation") {
                params.push((n, value.to_string(), s.parts.len()));
            } else if number(key, "Variation").is_some() {
                s.parts.push(Line { text: value.into(), nth: s.parts.len() + 1, ..Line::default() });
            } else {
                s.head.push(l.clone());
            }
        }
        let params = params.into_iter().map(|(n, text, nth)| {
            let above = nth.checked_sub(1).and_then(|k| field(&s.parts[k].text, "Designator"));
            let of = of.remove(&n).or_else(|| above.filter(|_| field(&text, "Designator").is_none()).map(str::to_string));
            let own = above.is_some() && above == of.as_deref().or(field(&text, "Designator"));
            Line { nth: if own { nth } else { 0 }, text, of, done: false }
        });
        s.params = params.collect();
        s
    }

    /// Which line is of the part of the parameter `l`.
    fn part_of(&self, l: &Line) -> Option<usize> {
        let after = self.parts.iter().position(|p| l.nth > 0 && p.nth == l.nth);
        after.or_else(|| self.parts.iter().position(|p| field(&p.text, "Designator") == l.of.as_deref().or(field(&l.text, "Designator"))))
    }

    /// Take out the parameters of parts that have no line and give their names: Altium would give
    /// them to another part.
    fn without_part(&mut self) -> Vec<String> {
        let (own, lost): (Vec<Line>, Vec<Line>) = std::mem::take(&mut self.params).into_iter().partition(|l| self.part_of(l).is_some());
        self.params = own;
        lost.iter().map(|l| format!("{} of {}", field(&l.text, "ParameterName").unwrap_or("a parameter"), l.of.as_deref().or(field(&l.text, "Designator")).unwrap_or("a part"))).collect()
    }

    fn new(name: &str) -> Section {
        let id = profile_guid(&format!("variant {name}"));
        Section { head: vec![format!("UniqueID={}", id.trim_matches(['{', '}'])), format!("Description={name}"), "AllowFabrication=0".into(), "ParameterCount=0".into(), "VariationCount=0".into(), "ParamVariationCount=0".into(), String::new()], ..Default::default() }
    }

    fn lines(self) -> Vec<String> {
        let mut after = vec![vec![]; self.parts.len()];
        self.params.iter().filter_map(|l| Some((self.part_of(l)?, l))).for_each(|(k, l)| after[k].push(l));
        let (mut parts, mut n) = (vec![format!("VariationCount={}", self.parts.len())], 0);
        for (k, l) in self.parts.iter().enumerate() {
            parts.push(format!("Variation{}={}", k + 1, l.text));
            for q in &after[k] {
                n += 1;
                parts.push(format!("ParamVariation{n}={}", q.text));
                parts.extend(q.of.iter().map(|d| format!("ParamDesignator{n}={d}")));
            }
        }
        let mut out: Vec<String> = vec![];
        let (mut parts, mut params) = (Some(parts), Some(vec![format!("ParamVariationCount={n}")]));
        for l in &self.head {
            match l.split('=').next() {
                Some("VariationCount") => out.extend(parts.take().into_iter().flatten()),
                Some("ParamVariationCount") => out.extend(params.take().into_iter().flatten()),
                _ => out.push(l.clone()),
            }
        }
        // A section without the counts gets them before the empty line it ends in.
        let end = out.iter().rposition(|l| !l.is_empty()).map_or(0, |i| i + 1);
        out.splice(end..end, parts.into_iter().chain(params).flatten().collect::<Vec<_>>());
        // The count goes after them all, also where an older export of ours has it first.
        let last = out.iter().rposition(|l| l.starts_with("Variation") || l.starts_with("Param"));
        if let (Some(at), Some(last)) = (out.iter().position(|l| l.starts_with("ParamVariationCount=")), last) && at < last {
            out[at..=last].rotate_left(1);
        }
        out
    }

    /// Whether the part `id`, called `name`, has a line.
    fn has(&self, id: &str, name: &str) -> bool {
        self.parts.iter().any(|l| is_of(&l.text, id, name))
    }

    /// Make the lines of the part `id` say what `now` does with it. `was` is what they said.
    fn part(&mut self, id: &str, was: Option<&Part>, now: Option<&Part>) {
        let none = Part::default();
        let (was, new) = (was.unwrap_or(&none), now.unwrap_or(&none));
        let old = if was.designator.is_empty() { &new.designator } else { &was.designator };
        let name = if new.designator.is_empty() { old } else { &new.designator };
        let at = self.parts.iter().position(|l| !l.done && is_of(&l.text, id, old));
        // Altium writes a space where there is no alternate part.
        let (kind, alternate) = if new.off { ("1", " ") } else if new.alternate.is_empty() { ("0", " ") } else { ("2", new.alternate.as_str()) };
        // A part that stays fitted needs a line too when it has parameters: they go after it.
        let plain = kind == "0" && new.params.is_empty();
        if (was.off, &was.alternate) != (new.off, &new.alternate) || at.is_none() || plain {
            match at {
                Some(at) if plain => drop(self.parts.remove(at)),
                Some(at) => (self.parts[at].text, self.parts[at].done) = (with(&with(&with(&unlinked(&self.parts[at].text), "Designator", name), "Kind", kind), "AlternatePart", alternate), true),
                None if plain => {}
                None => self.parts.push(Line { text: format!("Designator={name}|UniqueId={}|Kind={kind}|AlternatePart={alternate}", if id.starts_with('\\') { id } else { "" }), done: true, ..Line::default() }),
            }
        } else if let Some(at) = at && was.designator != new.designator {
            (self.parts[at].text, self.parts[at].done) = (with(&self.parts[at].text, "Designator", name), true);
        }
        let of = |l: &Line| !l.done && l.of.as_deref().or(field(&l.text, "Designator")) == Some(old.as_str());
        self.params.retain(|l| !of(l) || field(&l.text, "ParameterName").is_some_and(|n| new.params.iter().any(|(q, _)| q == n)));
        let there = self.params.len();
        for (n, v) in &new.params {
            match self.params[..there].iter().position(|l| of(l) && field(&l.text, "ParameterName") == Some(n)) {
                Some(i) => self.params[i].text = with(&self.params[i].text, "VariantValue", v),
                None => self.params.push(Line { text: format!("ParameterName={n}|VariantValue={v}"), of: Some(name.clone()), done: true, nth: 0 }),
            }
        }
        for l in self.params.iter_mut().filter(|l| of(l)) {
            if l.of.is_some() { l.of = Some(name.clone()) } else { l.text = with(&l.text, "Designator", name) }
            l.done = true;
        }
    }
}

/// What a part's flags are called in a warning.
fn flag_words(p: &Part) -> Vec<&'static str> {
    let mut out = vec![];
    if p.not_in_bom { out.push("not in the BOM"); }
    if p.not_in_pos_files { out.push("not in the position files"); }
    if p.not_on_board { out.push("not on board"); }
    out
}

/// For each variant of `now`, the one of `was` it came from: the one with its name, or one left
/// over on both sides that does the same and so was renamed.
fn renamed_from(was: &[Built], now: &[Built]) -> Vec<Option<usize>> {
    let mut from: Vec<Option<usize>> = now.iter().map(|n| was.iter().position(|w| w.name == n.name)).collect();
    for (k, n) in now.iter().enumerate() {
        if from[k].is_none() {
            from[k] = (0..was.len()).find(|w| !from.contains(&Some(*w)) && !n.parts.is_empty() && was[*w].parts == n.parts);
        }
    }
    // Variants that change nothing all look the same, so one was renamed only if no other could be meant.
    let gone: Vec<usize> = (0..was.len()).filter(|w| !from.contains(&Some(*w)) && was[*w].parts.is_empty()).collect();
    let new: Vec<usize> = (0..now.len()).filter(|k| from[*k].is_none() && now[*k].parts.is_empty()).collect();
    if let ([w], [k]) = (&gone[..], &new[..]) {
        from[*k] = Some(*w);
    }
    from
}

/// `file` with its variants `was` turned into `now`, and what could not be written.
pub fn patch(file: &[u8], was: &[Built], now: &[Built]) -> (Vec<u8>, Vec<String>) {
    let flags: Vec<String> = now.iter().flat_map(|n| n.parts.values().filter_map(|p| {
        let words = flag_words(p);
        if words.is_empty() { None } else { Some(format!("{} in variant {} ({})", p.designator, n.name, words.join(", "))) }
    })).collect();
    if was == now {
        return (file.to_vec(), flags);
    }
    let from = renamed_from(was, now);
    let mut left = vec![];
    // An older file is not UTF-8: each byte stands for itself there and back.
    let utf8 = std::str::from_utf8(file);
    let text = utf8.map_or_else(|_| file.iter().map(|b| char::from(*b)).collect(), str::to_string);
    let eol = if text.contains('\n') && !text.contains("\r\n") { "\n" } else { "\r\n" };
    // The sections of the variants, and the rest of the file with the place they were in.
    let (mut sections, mut rest, mut place, mut inside): (Vec<Vec<String>>, Vec<&str>, _, _) = (vec![], vec![], None, false);
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.starts_with('[') {
            inside = line.strip_prefix("[ProjectVariant").and_then(|l| l.strip_suffix(']')).is_some_and(|n| n.parse::<usize>().is_ok());
            if inside {
                place.get_or_insert(rest.len());
                sections.push(vec![]);
                continue;
            }
        }
        match sections.last_mut().filter(|_| inside) {
            Some(s) => s.push(line.to_string()),
            None => rest.push(raw),
        }
    }
    let mut new = String::new();
    for (k, (n, from)) in now.iter().zip(&from).enumerate() {
        let old = from.and_then(|w| Some((&was[w], sections.get(w)?)));
        let lines = match old {
            Some((w, lines)) if w == n => lines.clone(),
            _ => {
                let mut s = old.map_or_else(|| Section::new(&n.name), |(_, l)| Section::read(l));
                let none = BTreeMap::new();
                let before = old.map_or(&none, |(w, _)| &w.parts);
                // New lines go in by designator, once the parts that the file has a line for are done.
                let place = |id: &String| (!before.contains_key(id), before.get(id).or_else(|| n.parts.get(id)).map(|p| designator_key(&p.designator)));
                let mut ids: Vec<&String> = before.keys().chain(n.parts.keys().filter(|id| !before.contains_key(*id))).collect();
                ids.sort_by_cached_key(|id| place(id));
                for id in ids {
                    let (w, mut p) = (before.get(id), n.parts.get(id).cloned());
                    // An older export of ours has no line for one that stays fitted with parameters.
                    if w == p.as_ref() && p.as_ref().is_none_or(|p| p.params.is_empty() || s.has(id, &p.designator)) {
                        continue;
                    }
                    if let Some(p) = &mut p {
                        // Those are what the lines are made of.
                        let bad = |s: &str| s.contains(['|', '\r', '\n']);
                        let odd: Vec<String> = p.params.iter().filter(|(a, b)| bad(a) || bad(b) || a.contains('=')).map(|(a, _)| a.clone()).collect();
                        if p.off && !p.alternate.is_empty() {
                            left.push(format!("the alternate part of {} in variant {} (it is not fitted there)", p.designator, n.name));
                        }
                        if !odd.is_empty() {
                            left.push(format!("{} of {} in variant {}", odd.join(", "), p.designator, n.name));
                            p.params.retain(|(a, _)| !odd.contains(a));
                        }
                    }
                    s.part(id, w, p.as_ref());
                }
                left.extend(s.without_part().into_iter().map(|q| format!("{q} in variant {} (the design has no such part)", n.name)));
                for l in &mut s.head {
                    if l.split_once('=').is_some_and(|(k, _)| k.eq_ignore_ascii_case("Description")) {
                        *l = format!("Description={}", n.name);
                    }
                }
                s.lines()
            }
        };
        new.push_str(&format!("[ProjectVariant{}]{eol}", k + 1));
        for l in &lines {
            new.push_str(l);
            new.push_str(eol);
        }
        if lines.last().is_none_or(|l| !l.is_empty()) {
            new.push_str(eol);
        }
    }
    let renamed: Vec<(&str, &str)> = now.iter().zip(&from).filter_map(|(n, w)| Some((was[(*w)?].name.as_str(), n.name.as_str()))).filter(|(a, b)| a != b).collect();
    // The outputs that are made of a variant name it.
    let named = |raw: &str| -> Option<String> {
        let line = raw.trim_end_matches(['\r', '\n']);
        let (key, value) = line.split_once('=')?;
        let is = key == "CurrentVariant" || number(key, "OutputVariantName").is_some();
        let (_, to) = renamed.iter().find(|(a, _)| is && *a == value)?;
        Some(format!("{key}={to}{}", &raw[line.len()..]))
    };
    let place = place.unwrap_or(rest.len());
    let part = |lines: &[&str]| lines.iter().map(|l| named(l).unwrap_or_else(|| l.to_string())).collect::<String>();
    let mut out = part(&rest[..place]);
    if place == rest.len() && !new.is_empty() && !out.is_empty() {
        out.push_str(if out.ends_with('\n') { eol } else { "\r\n\r\n" });
    }
    out.push_str(&new);
    out.push_str(&part(&rest[place..]));
    // Altium marks a project file with letters outside ASCII as UTF-8.
    if file.is_ascii() && !out.is_ascii() {
        out.insert(0, '\u{feff}');
    }
    let bytes = match utf8 {
        Ok(_) => out.into_bytes(),
        Err(_) => out.chars().flat_map(|c| u8::try_from(c).map_or_else(|_| c.to_string().into_bytes(), |b| vec![b])).collect(),
    };
    left.extend(flags);
    left.extend(flags);
    (bytes, left)
}

/// What to say of the variants that were written: what a line cannot hold.
pub fn warning(file: &str, left: &[String]) -> Option<String> {
    (!left.is_empty()).then(|| format!("{file}: {} not written, as the .PrjPcb has no line that can hold it: set it in Altium under Project > Variants if you need it", left.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_empty_variant_keeps_its_section_and_output_names() {
        let file = b"[Design]\r\nVersion=1.0\r\n\r\n[ProjectVariant1]\r\nUniqueID=ABC\r\nDescription=Full\r\nAllowFabrication=0\r\nParameterCount=0\r\nVariationCount=0\r\nParamVariationCount=0\r\n\r\n[OutputGroup1]\r\nOutputVariantName1=Full\r\n";
        let was = [Built { name: "Full".into(), parts: BTreeMap::new() }];
        let now = [Built { name: "Production".into(), parts: BTreeMap::new() }];
        let (out, left) = patch(file, &was, &now);
        assert!(left.is_empty(), "{left:?}");
        let text = String::from_utf8(out).expect("UTF-8");
        assert!(text.contains("UniqueID=ABC"), "{text}");
        assert!(text.contains("Description=Production"), "{text}");
        assert!(text.contains("OutputVariantName1=Production"), "{text}");
        assert!(!text.contains("OutputVariantName1=Full"), "{text}");
    }

    #[test]
    fn empty_variants_that_could_be_mixed_up_are_not_taken_as_renamed() {
        let file = b"[Design]\r\nVersion=1.0\r\n\r\n[ProjectVariant1]\r\nUniqueID=ABC\r\nDescription=One\r\n\r\n[ProjectVariant2]\r\nUniqueID=DEF\r\nDescription=Two\r\n\r\n";
        let empty = |name: &str| Built { name: name.into(), parts: BTreeMap::new() };
        let (out, _) = patch(file, &[empty("One"), empty("Two")], &[empty("Three")]);
        let text = String::from_utf8(out).expect("UTF-8");
        assert!(text.contains("Description=Three"), "{text}");
        assert!(!text.contains("UniqueID=ABC") && !text.contains("UniqueID=DEF"), "{text}");
    }
}
