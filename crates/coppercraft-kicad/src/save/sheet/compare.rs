//! The check of the sheets after a save: they are read again, and what they do not say is named.

use super::names::{Use, off, root_id, uses, variant};
use super::{Done, same_look, stream};
use crate::project::{Imported, VARIANT};
use crate::save::board::{Key, key};
use crate::save::compare::{Report, fields_within, other_params, within};
use crate::save::told::{self, Kinds};
use coppercraft_connect::channels::expand;
use coppercraft_connect::{Netlist, child_sheet, netlist, netlist_of};
use coppercraft_model::contact::port_ends;
use coppercraft_model::frame::item_name;
use coppercraft_model::geom::Point;
use coppercraft_model::sch::{Component, FrameAlign, Item, Justify, Kind, Pin, Shape, Sheet, SheetSymbol, Style, Symbol};
use coppercraft_model::sch_look::TEXT_H;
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

/// What several lines of text say, and the places that can be KiCad's place of them: KiCad has one place
/// and no box, and the box here follows from the words. `size` is the height of the letters the box was made for.
fn wording(i: &Item, size: Option<i64>) -> Option<(serde_json::Value, Vec<Point>)> {
    let height = |n: i64| if n > 0 { n } else { TEXT_H };
    let said = |t: &str| t.trim_end_matches('\n').to_string();
    match &i.kind {
        Kind::Text(t) => {
            let align = match t.justify {
                Justify::BottomLeft | Justify::MiddleLeft | Justify::TopLeft => FrameAlign::Left,
                Justify::BottomCentre | Justify::MiddleCentre | Justify::TopCentre => FrameAlign::Centre,
                Justify::BottomRight | Justify::MiddleRight | Justify::TopRight => FrameAlign::Right,
            };
            Some((serde_json::json!({ "text": said(&t.text), "size": height(t.size), "font": t.font, "color": i.style.color, "align": align, "angle": t.angle }), vec![t.at]))
        }
        Kind::TextFrame(f) if f.style.no_wrap && !f.border && !f.fill && !f.note => {
            let pad = height(size.unwrap_or(f.size)) / 3;
            let (left, right, low, high) = (f.a.x.min(f.b.x), f.a.x.max(f.b.x), f.a.y.min(f.b.y), f.a.y.max(f.b.y));
            let x = match f.style.align {
                FrameAlign::Left => left + pad,
                FrameAlign::Centre => i64::midpoint(left, right),
                FrameAlign::Right => right - pad,
            };
            let at = [low + pad, i64::midpoint(low, high), high - pad].map(|y| Point { x, y }).to_vec();
            Some((serde_json::json!({ "text": said(&f.text), "size": height(f.size), "font": f.font, "color": f.color, "align": f.style.align, "angle": 0.0 }), at))
        }
        _ => None,
    }
}

/// What of the text `now`, which was `old`, is not in `file`, when KiCad has it as several lines. None for any other thing.
fn lines_of_text(old: Option<&Item>, now: &Item, file: &Item) -> Option<Vec<String>> {
    if !matches!((&now.kind, &file.kind), (Kind::TextFrame(_), Kind::TextFrame(_) | Kind::Text(_)) | (Kind::Text(_), Kind::TextFrame(_))) { return None }
    let frame = |i: &Item| if let Kind::TextFrame(f) = &i.kind { Some((f.size, f.b - f.a)) } else { None };
    let was = old.and_then(frame);
    let ((a, here), (b, there)) = (wording(now, was.map(|w| w.0))?, wording(file, None)?);
    let mut out = fields_within(&a, &b, &[], NEAR);
    if !here.iter().any(|p| there.iter().any(|q| near(*p, *q))) { out.push("place".into()) }
    if was.zip(frame(now)).is_some_and(|(w, n)| w.1 != n.1) { out.push("box".into()) }
    Some(out)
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
fn ranks<'a>(items: impl Iterator<Item = &'a Item>, key: &dyn Fn(&Item) -> Option<Key>) -> HashMap<Id, (String, usize)> {
    let by: BTreeMap<Key, Id> = items.filter_map(|i| Some((key(i)?, i.id))).collect();
    ranked(by.into_iter()).map(|(k, id)| (id, k)).collect()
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
    let ranks = ranks(s.items.iter().map(|i| &**i), &|i| done.keys.get(&i.id).cloned());
    let mut known: HashMap<&str, usize> = HashMap::new();
    for i in &s.items {
        let old = done.pairs.get(&i.id).and_then(|id| was.get(id)).copied();
        let id = ranks.get(&i.id);
        let one = id.map_or_else(|| format!("{:?}", i.id), |(id, _)| id.clone());
        let Kinds { missing, other: unlike, .. } = told::on_sheet(&i.kind);
        if let Some((id, _)) = id { *known.entry(id).or_default() += 1 }
        let twin = id.and_then(|(id, rank)| there.get(id.as_str())?.get(*rank)).copied();
        let twin = twin.or_else(|| file.items.iter().map(|t| &**t).find(|t| id.is_none() && differences(i, t).is_empty()));
        let other = |t: &Item| match (&i.kind, &t.kind) {
            (Kind::SheetSymbol(a), Kind::SheetSymbol(b)) if !opens(a, b) => Some("sheet file".to_string()),
            _ => None,
        };
        if let Some(t) = twin.filter(|_| old.is_some_and(|w| same_look(w, i))) {
            // What was not changed here has to be as it was, and no more than that.
            let names: BTreeSet<String> = differences(i, t).into_iter().chain(differences(t, i)).chain(other(t)).collect();
            if !names.is_empty() {
                r.tell(if shared { told::ONE_FILE } else { unlike }, one, describe(i), if shared { format!("it was changed on another sheet, and {ONE_FILE}") } else { format!("the KiCad file has another {}", Vec::from_iter(names).join(", ")) });
            }
            continue;
        }
        if let Some(mine) = segments(i) {
            let drawn = |[a, b]: &[Point; 2]| lines.iter().any(|(t, [c, d])| one_line(i, t) && (near(*a, *c) && near(*b, *d) || near(*a, *d) && near(*b, *c)));
            if !mine.iter().all(drawn) { r.tell(unlike, one, describe(i), "is not in the KiCad file as it is here") }
            continue;
        }
        let Some(twin) = twin else {
            r.tell(missing, one, describe(i), "is not in the KiCad file");
            continue;
        };
        // The points of a port follow from its type there, so with another type they are others too.
        let turned = matches!((old.map(|w| &w.kind), &i.kind), (Some(Kind::Port(w)), Kind::Port(p)) if w.io != p.io && w.style == p.style);
        let names = lines_of_text(old, i, twin).unwrap_or_else(|| differences(i, twin));
        let names: Vec<String> = names.into_iter().filter(|n| !(turned && n == "style")).chain(other(twin)).collect();
        if !names.is_empty() { r.tell(unlike, one, describe(i), format!("the KiCad file has another {}", names.join(", "))) }
    }
    let here: HashSet<&String> = s.items.iter().filter_map(|i| done.log.placed.get(&(None, i.id))).flatten().collect();
    let elsewhere: HashSet<&String> = if shared { done.log.placed.values().flatten().filter(|id| !here.contains(id)).collect() } else { HashSet::new() };
    for i in file.items.iter().filter(|i| stream(i).is_some_and(|id| elsewhere.contains(&id.to_string()))) {
        r.tell(told::ONE_FILE, stream(i).unwrap_or_default().into(), describe(i), format!("it is new on another sheet, and {ONE_FILE}"));
    }
    let kept = |id: &str, rank: usize| known.get(id).is_some_and(|n| rank < *n) || done.helpers.contains(id) || done.log.uuids.contains(id) && !was.values().any(|w| stream(w) == Some(id));
    let more = |(id, all): (&&str, &Vec<&Item>)| all.iter().enumerate().find(|(rank, _)| !kept(id, *rank)).map(|(_, i)| i.id);
    let more: HashSet<Id> = there.iter().filter_map(more).collect();
    for i in file.items.iter().filter(|i| more.contains(&i.id)) {
        r.tell(told::on_sheet(&i.kind).left, stream(i).unwrap_or_default().into(), describe(i), "was taken out here and is still in the KiCad file");
    }
}

/// The fields of a sheet besides what is on it.
fn settings(was: Option<&Sheet>, now: &Sheet, file: &Sheet, r: &mut Report) {
    const DONE: [&str; 5] = ["id", "file", "items", "params", "imported"];
    let bare = |s: &Sheet| json!(&Sheet { items: vec![], ..s.clone() });
    let (b, c) = (bare(now), bare(file));
    let mut out = match was {
        Some(_) => fields_within(&b, &c, &DONE, NEAR),
        None if b.get("size") != c.get("size") => vec!["size".to_string()],
        None => vec![],
    };
    out.extend(other_params(&now.params, &file.params));
    if !out.is_empty() {
        r.say(told::SHEET, format!("sheet {}", now.name), format!("its {} is not written to the KiCad files: make the change in KiCad too", out.join(", ")));
    }
}

/// A part in one use of its sheet: the path, its KiCad id and its place among those of that id.
type Place<'a> = (&'a str, (String, usize));

/// What the parts are called in each use of the sheets.
fn called(all: &[Use]) -> BTreeMap<Place<'_>, &(String, u32)> {
    all.iter().flat_map(|u| {
        let parts: BTreeMap<Key, _> = u.parts.iter().map(|(k, v)| (k.clone(), v)).collect();
        ranked(parts.into_iter()).map(|(k, v)| ((u.path.as_str(), k), v))
    }).collect()
}

/// The groups of pins that are joined, with the names of their nets.
type Groups = BTreeMap<BTreeSet<(String, String)>, String>;

fn groups(all: Netlist) -> Groups {
    all.nets.into_iter().map(|n| (n.pins.into_iter().map(|p| (p.designator, p.pin)).collect::<BTreeSet<_>>(), n.name)).filter(|(p, _)| !p.is_empty()).collect()
}

/// The groups where each symbol is a part of its own, called by its path in KiCad: many can be called `R?`.
/// The second is what they are called by.
fn by_symbol(p: &Project, uses: &[Use], key: &dyn Fn(&Item) -> Option<Key>) -> (Groups, HashMap<String, String>) {
    let (mut design, mut called) = (expand(p), HashMap::new());
    for u in uses {
        let items = &mut design.project.to_mut().sheets[u.at].items;
        let ranks = ranks(items.iter().map(|i| &**i).filter(|i| matches!(i.kind, Kind::Component(_))), key);
        for i in items {
            let Some((id, rank)) = ranks.get(&i.id) else { continue };
            if let Kind::Component(c) = &mut i.kind {
                let name = format!("{}/{id}/{rank}", u.path);
                called.insert(name.clone(), std::mem::replace(&mut c.designator, name));
            }
        }
    }
    (groups(netlist_of(&design)), called)
}

/// Name the groups that are only in one of these.
fn joined(ours: &Groups, file: &Groups, called: &dyn Fn(&str) -> String, r: &mut Report) {
    for (pins, name) in ours.iter().filter(|(p, _)| !file.contains_key(*p)) {
        let some: Vec<String> = pins.iter().take(4).map(|(d, p)| format!("{}.{p}", called(d))).collect();
        r.nets.push(format!("{name} joins {}{} here and not in the KiCad files", some.join(", "), if pins.len() > 4 { " and more" } else { "" }));
    }
    // A pin can be on a net there that it is on none of here.
    for (pins, name) in file.iter().filter(|(p, _)| p.len() > 1 && !ours.contains_key(*p)) {
        if !ours.keys().any(|o| !o.is_disjoint(pins)) { r.nets.push(format!("{name} is only in the KiCad files")) }
    }
}

/// The nets have to be the same: another one would be another circuit. `there` is the uses of the sheets of `again`.
fn nets(now: &Project, again: &Project, twins: &[Option<usize>], (done, there): (&Done, &[Use]), r: &mut Report) {
    let mut held = now.clone();
    let kept: Vec<usize> = (0..now.sheets.len()).filter(|&k| twins[k].is_some()).collect();
    held.sheets = kept.iter().map(|&k| now.sheets[k].clone()).collect();
    let (ours, file) = (groups(netlist(&held)), groups(netlist(again)));
    for (pins, name) in &ours {
        if let Some(n) = file.get(pins).filter(|n| *n != name) { r.say(told::NET, format!("net {name}"), format!("it is called {n} in the KiCad files")) }
    }
    joined(&ours, &file, &|d| d.to_string(), r);
    if r.nets.is_empty() {
        let mine = |i: &Item| done.keys.get(&i.id).cloned();
        let top = |k: usize| done.uses.iter().find(|u| u.sheet == kept[k] && u.path.matches('/').count() == 1).map(|u| u.path[1..].to_string());
        let (ours, called) = by_symbol(&held, &uses(&held, &mine, &top), &mine);
        let (file, _) = by_symbol(again, there, &|i| key(&i.origin));
        joined(&ours, &file, &|d| called.get(d).cloned().unwrap_or_else(|| d.to_string()), r);
    }
}

fn variants(was: &Project, now: &Project, again: &Project, done: &Done, r: &mut Report) {
    if off(now) != off(again) {
        let (a, b) = (off(now), off(again));
        let mut names: Vec<&String> = a.symmetric_difference(&b).collect();
        names.sort();
        // The parts on a sheet that is used more than once.
        let file = |u: &&Use| done.files[u.sheet].as_ref();
        let many: HashSet<&str> = done.uses.iter().filter(|u| done.uses.iter().filter(|w| file(w) == file(u)).count() > 1).flat_map(|u| u.parts.values()).map(|(name, _)| name.as_str()).collect();
        for n in names {
            r.say(told::FITTED, n.clone(), match (a.contains(n), many.contains(n.as_str())) {
                (true, true) => "it is not fitted here, and fitted in the KiCad file: KiCad has one setting for all uses of a sheet",
                (true, false) => "it is not fitted here, and fitted in the KiCad file: set Do not populate on its symbol in KiCad too",
                (false, true) => "it is fitted here, and not in the KiCad file: KiCad has one setting for all uses of a sheet",
                (false, false) => "it is fitted here, and not in the KiCad file: clear Do not populate on its symbol in KiCad too",
            });
        }
    }
    let of = |p: &Project, name: &str| variant(p, name).map(|v| json!(&v));
    let names: BTreeSet<&str> = was.variants.iter().chain(&now.variants).map(|v| v.name.as_str()).filter(|n| *n != VARIANT).collect();
    for n in names {
        if of(was, n) != of(now, n) && of(now, n) != of(again, n) {
            r.say(told::VARIANT, format!("variant {n}"), "the change is not written to the KiCad files: make it in KiCad too");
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
            None => mine.say(told::SHEET_SHUT, format!("sheet {}", s.name), "no sheet symbol opens it, so KiCad does not have it: place a sheet symbol for it"),
        }
        out.append(&mut mine.out);
    }
    for (i, w) in was.project.sheets.iter().enumerate().filter(|(i, _)| !done.twins.contains(&Some(*i))) {
        if again.sheets.iter().any(|s| s.path == was.sheets[i].path) && !done.files.iter().flatten().any(|f| *f == was.sheets[i].path) {
            r.say(told::SHEET_LEFT, format!("sheet {}", w.name), "was taken out here and is still in the KiCad files");
        }
    }
    // Two sheets of one file say one thing twice.
    let mut told = HashSet::new();
    out.retain(|u| told.insert((u.file.clone(), u.object.clone(), u.what.clone())));
    let top = again.sheets.first().and_then(|s| s.path.file_name()).unwrap_or_default().to_string_lossy();
    let mut whole = Report { file: &top, out: vec![], nets: vec![] };
    variants(&was.project, now, &again.project, done, &mut whole);
    // With no edit there is nothing to work the nets out for.
    if !done.texts.is_empty() || !out.is_empty() || now.sheets.len() != was.project.sheets.len() {
        let roots: Vec<String> = again.sheets.iter().map(|s| root_id(&s.text)).collect();
        let all = uses(&again.project, &|i| key(&i.origin), &|k| roots.get(k).cloned());
        let there = called(&all);
        for (_, v) in called(&done.uses).into_iter().filter(|(k, v)| there.get(k) != Some(v)) {
            whole.say(told::DESIGNATOR, &v.0, "it has another designator or unit in the KiCad file");
        }
        nets(now, &again.project, &twins, (done, &all), &mut whole);
    }
    r.out.append(&mut out);
    r.out.append(&mut whole.out);
    r.nets.append(&mut whole.nets);
}
