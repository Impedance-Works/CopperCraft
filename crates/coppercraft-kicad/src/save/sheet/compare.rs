//! The check of the sheets after a save: they are read again, and what they do not say is named.

use super::names::{Use, off, root_id, uses, variant};
use super::{Done, same_look, stream};
use crate::project::{Imported, VARIANT};
use crate::save::board::{Key, key};
use crate::save::compare::{Report, fields_within, other_params, within};
use coppercraft_connect::{child_sheet, netlist};
use coppercraft_model::contact::port_ends;
use coppercraft_model::frame::item_name;
use coppercraft_model::geom::Point;
use coppercraft_model::sch::{Component, Item, Kind, Pin, Shape, Sheet, SheetSymbol, Style, Symbol};
use coppercraft_model::{Id, Project};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

/// A KiCad sheet has four decimals of a millimetre.
const NEAR: u64 = 100;

macro_rules! json {
    ($of:expr) => {
        serde_json::to_value($of).unwrap_or_default()
    };
}

fn near(a: Point, b: Point) -> bool {
    a.x.abs_diff(b.x) <= NEAR && a.y.abs_diff(b.y) <= NEAR
}

/// Whether a shape of a symbol shows a parameter, which KiCad has as a field of the part.
fn is_field(s: &Shape) -> bool {
    matches!(s, Shape::Text(t) if t.text.starts_with('.'))
}

/// What of the symbol `a` is not in `b`, but for how KiCad says the same another way.
fn drawing(a: &Symbol, b: &Symbol) -> Option<String> {
    // The pins of one unit are on the symbol alone, and `~` is no name.
    let pins = |s: &Symbol| {
        let mut all: Vec<Pin> = s.pins.iter().map(|p| Pin { part: 0, hide_name: p.hide_name || matches!(p.name.as_str(), "" | "~"), name: if p.name == "~" { String::new() } else { p.name.clone() }, ..p.clone() }).collect();
        all.sort_by(|a, b| a.number.cmp(&b.number));
        json!(all)
    };
    let shapes = |s: &Symbol| json!(s.shapes.iter().filter(|s| !is_field(s)).collect::<Vec<_>>());
    (!within(&pins(a), &pins(b), NEAR) || !within(&shapes(a), &shapes(b), NEAR)).then(|| "symbol".into())
}

/// What of a part is not in `b` as it is in `a`. What it is called is compared for each use of its sheet.
fn part(a: &Component, b: &Component) -> Vec<String> {
    let mut out = fields_within(&json!(a), &json!(b), &["type", "designator", "part", "unique_id", "params", "attrs", "symbol", "shown"], NEAR);
    out.extend(other_params(&a.params, &b.params));
    out.extend(fields_within(&json!(&a.attrs), &json!(&b.attrs), &["channels"], NEAR));
    out.extend(drawing(&a.symbol, &b.symbol));
    let usual = a.shown.is_none() && a.symbol.shapes.iter().any(is_field);
    if !usual && !within(&json!(&a.shown), &json!(&b.shown), NEAR) { out.push("shown parameters".into()) }
    out
}

/// What of a thing is not in `b` as it is in `a`.
fn differences(a: &Item, b: &Item) -> Vec<String> {
    let mut out = match (&a.kind, &b.kind) {
        (Kind::Component(a), Kind::Component(b)) => part(a, b),
        (Kind::Port(p), Kind::Port(q)) => {
            // KiCad has no size for one, and connects it at one end.
            let mut out = fields_within(&json!(p), &json!(q), &["at", "width", "height"], NEAR);
            // Its points follow from its type there.
            if p.style.is_auto() { out.retain(|n| n != "style") }
            if !port_ends(p).iter().any(|a| port_ends(q).iter().any(|b| near(*a, *b))) { out.push("place".into()) }
            out
        }
        // What it opens is compared by the caller: here the file has a name of our own.
        (Kind::SheetSymbol(a), Kind::SheetSymbol(b)) => fields_within(&json!(a), &json!(b), &["file"], NEAR),
        (a, b) => fields_within(&json!(a), &json!(b), &[], NEAR),
    };
    // An ellipse that is not filled is hollow, whatever its style says.
    let look = |i: &Item| Style { hollow: i.style.hollow || matches!(&i.kind, Kind::Shape(Shape::Ellipse { filled: false, .. }) if i.style.fill.is_none()), ..i.style };
    out.extend(fields_within(&json!(look(a)), &json!(look(b)), &[], NEAR));
    out
}

/// What to call an item, with its place when it has no name.
pub(super) fn describe(i: &Item) -> String {
    let at = match &i.kind {
        Kind::Wire { points, .. } | Kind::Bus { points, .. } | Kind::SignalHarness { points, .. } => points.first().copied(),
        Kind::BusEntry { a, .. } | Kind::CompileMask { a, .. } => Some(*a),
        Kind::Junction { at } | Kind::NoErc { at, .. } => Some(*at),
        _ => None,
    };
    item_name(i) + &at.map_or(String::new(), |p| format!(" at {}, {} mm", p.x as f64 / 1e6, p.y as f64 / 1e6))
}

/// The straight pieces of a wire or bus.
fn segments(i: &Item) -> Option<Vec<[Point; 2]>> {
    let (Kind::Wire { points, .. } | Kind::Bus { points, .. }) = &i.kind else { return None };
    Some(points.windows(2).map(|w| [w[0], w[1]]).filter(|[a, b]| a != b).collect())
}

/// Whether two wires or buses look the same but for where they go.
fn one_line(a: &Item, b: &Item) -> bool {
    match (&a.kind, &b.kind) {
        (Kind::Wire { style: s, .. }, Kind::Wire { style: t, .. }) | (Kind::Bus { style: s, .. }, Kind::Bus { style: t, .. }) => s == t && a.style == b.style,
        _ => false,
    }
}

/// Which of the things on the sheet with its KiCad id each one is, where there is more than one.
fn ranks(s: &Sheet, was: &HashMap<Id, &Item>, done: &Done) -> HashMap<Id, usize> {
    let mut by: BTreeMap<Key, Id> = BTreeMap::new();
    by.extend(s.items.iter().filter_map(|i| Some((key(&was.get(done.pairs.get(&i.id)?)?.origin)?, i.id))));
    ranked(by.into_iter()).map(|((_, rank), id)| (id, rank)).collect()
}

/// These with their place among those of the same KiCad id. They are in order.
fn ranked<T>(all: impl Iterator<Item = (Key, T)>) -> impl Iterator<Item = ((String, usize), T)> {
    let mut last = (String::new(), 0);
    all.map(move |((id, _), v)| {
        last = if last.0 == id { (id, last.1 + 1) } else { (id, 0) };
        (last.clone(), v)
    })
}

/// The sheet of `again` that each sheet of the design is.
fn twins(again: &Imported, done: &Done) -> Vec<Option<usize>> {
    let mut left: Vec<usize> = (0..again.sheets.len()).collect();
    done.files.iter().map(|f| {
        let at = left.iter().position(|&i| Some(again.sheets[i].path.as_path()) == f.as_deref())?;
        Some(left.remove(at))
    }).collect()
}

const ONE_FILE: &str = "KiCad has one file for both: make the same change on each";

/// Compare one sheet with what its file says. `was` has the things as they were read, by id, and `opens`
/// says whether two sheet symbols open the same. With `shared`, another sheet here is the same file, and
/// what was done there is in this one too.
fn sheet(s: &Sheet, (file, shared): (&Sheet, bool), was: &HashMap<Id, &Item>, opens: &dyn Fn(&SheetSymbol, &SheetSymbol) -> bool, done: &Done, r: &mut Report) {
    let mut there: HashMap<&str, Vec<&Item>> = HashMap::new();
    file.items.iter().filter_map(|i| Some((stream(i)?, &**i))).for_each(|(id, i)| there.entry(id).or_default().push(i));
    let lines: Vec<(&Item, [Point; 2])> = file.items.iter().flat_map(|i| segments(i).unwrap_or_default().into_iter().map(move |s| (&**i, s))).collect();
    let ranks = ranks(s, was, done);
    let mut known: HashMap<&str, usize> = HashMap::new();
    for i in &s.items {
        let old = done.pairs.get(&i.id).and_then(|id| was.get(id)).copied();
        let made = done.log.placed.get(&i.id).and_then(|u| u.first()).map(String::as_str);
        let id = old.and_then(stream).or(made);
        if let Some(id) = id { *known.entry(id).or_default() += 1 }
        let same = old.is_some_and(|w| same_look(w, i));
        let twin = id.and_then(|id| there.get(id)).and_then(|t| t.get(ranks.get(&i.id).copied().unwrap_or(0))).copied();
        if same && (twin.is_some() || id.is_none()) {
            if shared && twin.is_some_and(|t| !differences(i, t).is_empty()) { r.say(describe(i), format!("it was changed on another sheet, and {ONE_FILE}")) }
            continue;
        }
        if let Some(mine) = segments(i) {
            let drawn = |[a, b]: &[Point; 2]| lines.iter().any(|(t, [c, d])| one_line(i, t) && (near(*a, *c) && near(*b, *d) || near(*a, *d) && near(*b, *c)));
            if !mine.iter().all(drawn) { r.say(describe(i), "is not in the KiCad file as it is here") }
            continue;
        }
        let twin = twin.or_else(|| file.items.iter().map(|t| &**t).find(|t| id.is_none() && differences(i, t).is_empty()));
        let Some(twin) = twin else {
            r.say(describe(i), "is not in the KiCad file");
            continue;
        };
        // What KiCad had another way before is no change that was made here.
        let mine = old.map(|w| differences(w, i));
        let mut names: Vec<String> = differences(i, twin).into_iter().filter(|n| mine.as_ref().is_none_or(|m| m.contains(n))).collect();
        if let (Kind::SheetSymbol(a), Kind::SheetSymbol(b)) = (&i.kind, &twin.kind) && !opens(a, b) { names.push("sheet file".into()) }
        if !names.is_empty() { r.say(describe(i), format!("the KiCad file has another {}", names.join(", "))) }
    }
    let here: HashSet<&String> = s.items.iter().filter_map(|i| done.log.placed.get(&i.id)).flatten().collect();
    let elsewhere: HashSet<&String> = if shared { done.log.placed.values().flatten().filter(|id| !here.contains(id)).collect() } else { HashSet::new() };
    for i in file.items.iter().filter(|i| stream(i).is_some_and(|id| elsewhere.contains(&id.to_string()))) {
        r.say(describe(i), format!("it is new on another sheet, and {ONE_FILE}"));
    }
    let kept = |id: &str, rank: usize| known.get(id).is_some_and(|n| rank < *n) || done.helpers.contains(id) || done.log.uuids.contains(id) && !was.values().any(|w| stream(w) == Some(id));
    let more = |(id, all): (&&str, &Vec<&Item>)| all.iter().enumerate().find(|(rank, _)| !kept(id, *rank)).map(|(_, i)| i.id);
    let more: HashSet<Id> = there.iter().filter_map(more).collect();
    for i in file.items.iter().filter(|i| more.contains(&i.id)) {
        r.say(describe(i), "was taken out here and is still in the KiCad file");
    }
}

/// The fields of a sheet besides what is on it.
fn settings(was: Option<&Sheet>, now: &Sheet, file: &Sheet, r: &mut Report) {
    const DONE: [&str; 5] = ["id", "file", "items", "params", "imported"];
    let bare = |s: &Sheet| json!(&Sheet { items: vec![], ..s.clone() });
    let (b, c) = (bare(now), bare(file));
    let mut out = match was {
        Some(w) => {
            let mine = fields_within(&bare(w), &b, &DONE, NEAR);
            fields_within(&b, &c, &DONE, NEAR).into_iter().filter(|n| mine.contains(n)).collect()
        }
        None if b.get("size") != c.get("size") => vec!["size".to_string()],
        None => vec![],
    };
    let mine = other_params(was.map_or(&[], |w| &w.params), &now.params);
    out.extend(other_params(&now.params, &file.params).into_iter().filter(|n| mine.contains(n)));
    if !out.is_empty() {
        r.say(format!("sheet {}", now.name), format!("its {} is not written to the KiCad files: make the change in KiCad too", out.join(", ")));
    }
}

/// What the parts are called in each use of the sheets.
fn called(all: &[Use]) -> BTreeMap<(&str, (String, usize)), &(String, u32)> {
    all.iter().flat_map(|u| {
        let parts: BTreeMap<Key, _> = u.parts.iter().map(|(k, v)| (k.clone(), v)).collect();
        ranked(parts.into_iter()).map(|(k, v)| ((u.path.as_str(), k), v))
    }).collect()
}

/// The groups of pins that are joined, with the names of their nets.
fn groups(p: &Project) -> BTreeMap<BTreeSet<(String, String)>, String> {
    netlist(p).nets.into_iter().map(|n| (n.pins.into_iter().map(|p| (p.designator, p.pin)).collect::<BTreeSet<_>>(), n.name)).filter(|(p, _)| !p.is_empty()).collect()
}

/// The nets have to be the same: another one would be another circuit.
fn nets(now: &Project, again: &Project, twins: &[Option<usize>], r: &mut Report) {
    let mut held = now.clone();
    let mut there = twins.iter();
    held.sheets.retain(|_| there.next().is_some_and(Option::is_some));
    let (ours, file) = (groups(&held), groups(again));
    for (pins, name) in &ours {
        match file.get(pins) {
            Some(n) if n == name => {}
            Some(n) => r.say(format!("net {name}"), format!("it is called {n} in the KiCad files")),
            None => {
                let some: Vec<String> = pins.iter().take(4).map(|(d, p)| format!("{d}.{p}")).collect();
                r.nets.push(format!("{name} joins {}{} here and not in the KiCad files", some.join(", "), if pins.len() > 4 { " and more" } else { "" }));
            }
        }
    }
    // A pin can be on a net there that it is on none of here.
    for (pins, name) in file.iter().filter(|(p, _)| p.len() > 1 && !ours.contains_key(*p)) {
        if !ours.keys().any(|o| !o.is_disjoint(pins)) { r.nets.push(format!("{name} is only in the KiCad files")) }
    }
}

fn variants(was: &Project, now: &Project, again: &Project, r: &mut Report) {
    if off(now) != off(again) {
        let (a, b) = (off(now), off(again));
        let mut names: Vec<&String> = a.symmetric_difference(&b).collect();
        names.sort();
        for n in names {
            r.say(n.clone(), if a.contains(n) { "it is not fitted here, and fitted in the KiCad file: KiCad has one setting for all uses of a sheet" } else { "it is fitted here, and not in the KiCad file: KiCad has one setting for all uses of a sheet" });
        }
    }
    let of = |p: &Project, name: &str| variant(p, name).map(|v| json!(&v));
    let names: BTreeSet<&str> = was.variants.iter().chain(&now.variants).map(|v| v.name.as_str()).filter(|n| *n != VARIANT).collect();
    for n in names {
        if of(was, n) != of(now, n) && of(now, n) != of(again, n) {
            r.say(format!("variant {n}"), "the change is not written to the KiCad files: make it in KiCad too");
        }
    }
}

/// Everything of the sheets that is not in the files, which were read again as `again`.
pub(in crate::save) fn sheets(was: &Imported, now: &Project, again: &Imported, done: &Done, r: &mut Report) {
    let items: HashMap<Id, &Item> = was.project.sheets.iter().flat_map(|s| s.items.iter()).map(|i| (i.id, &**i)).collect();
    let twins = twins(again, done);
    let opens = |a: &SheetSymbol, b: &SheetSymbol| child_sheet(now, a).and_then(|k| twins[k]) == child_sheet(&again.project, b);
    let mut out = vec![];
    for (k, s) in now.sheets.iter().enumerate() {
        let file = done.files[k].as_deref().and_then(Path::file_name).unwrap_or_default().to_string_lossy();
        let mut mine = Report { file: &file, out: vec![], nets: vec![] };
        match twins[k] {
            Some(i) => {
                let there = &again.project.sheets[i];
                let shared = done.files.iter().filter(|f| **f == done.files[k]).count() > 1;
                sheet(s, (there, shared), &items, &opens, done, &mut mine);
                settings(done.twins[k].map(|i| &*was.project.sheets[i]), s, there, &mut mine);
            }
            None => mine.say(format!("sheet {}", s.name), "no sheet symbol opens it, so KiCad does not have it: place a sheet symbol for it"),
        }
        out.append(&mut mine.out);
    }
    for (i, w) in was.project.sheets.iter().enumerate().filter(|(i, _)| !done.twins.contains(&Some(*i))) {
        if again.sheets.iter().any(|s| s.path == was.sheets[i].path) && !done.files.iter().flatten().any(|f| *f == was.sheets[i].path) {
            r.say(format!("sheet {}", w.name), "was taken out here and is still in the KiCad files");
        }
    }
    // Two sheets of one file say one thing twice.
    let mut told = HashSet::new();
    out.retain(|u| told.insert((u.file.clone(), u.object.clone(), u.what.clone())));
    let top = again.sheets.first().and_then(|s| s.path.file_name()).unwrap_or_default().to_string_lossy();
    let mut whole = Report { file: &top, out: vec![], nets: vec![] };
    variants(&was.project, now, &again.project, &mut whole);
    // With no edit there is nothing to work the nets out for.
    if !done.texts.is_empty() || !out.is_empty() || now.sheets.len() != was.project.sheets.len() {
        let roots: Vec<String> = again.sheets.iter().map(|s| root_id(&s.text)).collect();
        let all = uses(&again.project, &|i| key(&i.origin), &|k| roots.get(k).cloned());
        let there = called(&all);
        for (_, v) in called(&done.uses).into_iter().filter(|(k, v)| there.get(k) != Some(v)) {
            whole.say(&v.0, "it has another designator or unit in the KiCad file");
        }
        nets(now, &again.project, &twins, &mut whole);
    }
    r.out.append(&mut out);
    r.out.append(&mut whole.out);
    r.nets.append(&mut whole.nets);
}
