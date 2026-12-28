//! Sheet symbols and their pins.

use super::nodes::{Page, colour, effects};
use super::part::{field, value};
use crate::labels::escaped;
use crate::sch::io_shape;
use crate::sexpr::{Edits, Node, Ref, node};
use crate::util::mm;
use coppercraft_model::contact::entry_point;
use coppercraft_model::sch::{SheetEntry, SheetSymbol, Side, Style};
use crate::save::merge::{merge, place};

/// The angle of a pin on this side, and how its name is set.
fn side(s: Side) -> (f64, &'static str) {
    match s {
        Side::Left => (180.0, "left"),
        Side::Right => (0.0, "right"),
        Side::Top => (90.0, "right"),
        Side::Bottom => (270.0, "left"),
    }
}

fn look(e: &SheetEntry) -> Node {
    effects(e.font.size, &e.font.face, None, side(e.side).1)
}

fn pin(s: &SheetSymbol, e: &SheetEntry, pg: Page) -> Node {
    node("pin").str(&escaped(&e.name)).atom(io_shape(e.io)).child(pg.at(entry_point(s, e), side(e.side).0)).child(look(e))
}

/// The entry of `was` that each one of `now` is.
fn twins(was: &SheetSymbol, now: &SheetSymbol) -> Vec<Option<usize>> {
    let mut out = vec![None; now.entries.len()];
    let mut left: Vec<usize> = (0..was.entries.len()).collect();
    let ways: [&dyn Fn(&SheetEntry, &SheetEntry) -> bool; 3] = [&|a, b| a == b, &|a, b| a.name == b.name, &|a, b| (a.side, a.offset) == (b.side, b.offset)];
    for same in ways {
        for (e, twin) in now.entries.iter().zip(&mut out).filter(|t| t.1.is_none()) {
            *twin = left.iter().position(|&k| same(&was.entries[k], e)).map(|at| left.remove(at));
        }
    }
    out
}

/// The colour of the line or the inside of a sheet symbol.
fn paint<'a>(e: &mut Edits<'a>, n: Ref<'a>, name: &str, new: Option<u32>) {
    let color = new.map_or_else(|| node("color").int(0).int(0).int(0).int(0), colour);
    match n.find(name) {
        Some(l) => match l.find("color") {
            Some(old) => e.replace(old, &color),
            None => e.append(l, &color),
        },
        None => e.append(n, &node(name).child(color)),
    }
}

/// Write a changed sheet symbol. `file` is the sheet it opens where that is another one now.
pub(super) fn edit<'a>(e: &mut Edits<'a>, n: Ref<'a>, (was, a): (&SheetSymbol, &Style), (now, b): (&SheetSymbol, &Style), file: Option<&str>, pg: Page, ids: &mut dyn FnMut(Node) -> Node) {
    let nm = |s: &SheetSymbol| super::nanometres(pg.p(s.at));
    let (from, to) = (nm(was), nm(now));
    let by = (to.0 - from.0, to.1 - from.1);
    if let Some(at) = n.find("at").filter(|_| by != (0, 0)) {
        place(e, at, (at.nm(0).unwrap_or(0) + by.0, at.nm(1).unwrap_or(0) + by.1), 0.0);
    }
    if let Some(size) = n.find("size").filter(|_| was.size != now.size) {
        let of = |s: &SheetSymbol| node("size").num(mm(s.size.x)).num(mm(s.size.y));
        merge(e, size, &of(was), &of(now));
    }
    for (names, taller) in [(["Sheetname", "Sheet name"], 0), (["Sheetfile", "Sheet file"], now.size.y - was.size.y)] {
        let Some(p) = names.iter().find_map(|x| field(n, x)) else { continue };
        if let Some(at) = p.find("at").filter(|_| (by.0, by.1 + taller) != (0, 0)) {
            place(e, at, (at.nm(0).unwrap_or(0) + by.0, at.nm(1).unwrap_or(0) + by.1 + taller), at.num(2).unwrap_or(0.0));
        }
        match (names[0], file) {
            ("Sheetname", _) if was.name != now.name => value(e, p, &escaped(&now.name)),
            ("Sheetfile", Some(file)) => value(e, p, file),
            _ => {}
        }
    }
    if a.color != b.color { paint(e, n, "stroke", b.color) }
    if a.fill != b.fill { paint(e, n, "fill", b.fill) }
    let (pins, twins): (Vec<Ref>, _) = (n.find_all("pin").collect(), twins(was, now));
    for (_, p) in pins.iter().enumerate().filter(|(k, _)| !twins.contains(&Some(*k))) {
        e.remove(*p);
    }
    for (new, twin) in now.entries.iter().zip(twins) {
        let Some((old, p)) = twin.and_then(|k| Some((&was.entries[k], *pins.get(k)?))) else {
            let node = ids(pin(now, new, pg));
            e.append(n, &node);
            continue;
        };
        if old.name != new.name {
            if let Some(w) = p.arg(0) { e.replace(w, &Node::Str(escaped(&new.name))) }
        }
        if old.io != new.io {
            if let Some(w) = p.arg(1) { e.replace(w, &Node::Atom(io_shape(new.io).into())) }
        }
        let (x, y) = (entry_point(was, old), entry_point(now, new));
        if let Some(at) = p.find("at").filter(|_| x != y || old.side != new.side) {
            place(e, at, super::nanometres(pg.p(y)), side(new.side).0);
        }
        if let Some(l) = p.find("effects") { merge(e, l, &look(old), &look(new)) }
    }
}

/// Give a sheet symbol page numbers in the uses of its own sheet that are new.
pub(super) fn pages<'a>(e: &mut Edits<'a>, n: Ref<'a>, project: &str, paths: &[(String, u32)]) {
    if paths.is_empty() {
        return;
    }
    let new = || paths.iter().map(|(p, k)| node("path").str(p).child(node("page").str(&k.to_string())));
    let i = n.find("instances");
    match i.and_then(|i| i.find_all("project").find(|p| p.word(0) == project).or_else(|| i.find("project"))) {
        Some(p) => new().for_each(|x| e.append(p, &x)),
        None => {
            let all = node("project").str(project).children(new());
            match i {
                Some(i) => e.append(i, &all),
                None => e.append(n, &node("instances").child(all)),
            }
        }
    }
}

/// A sheet symbol KiCad does not have yet.
pub(super) fn new(s: &SheetSymbol, look: &Style, file: &str, uuid: &str, project: &str, paths: &[(String, u32)], pg: Page, ids: &mut dyn FnMut(Node) -> Node) -> Node {
    let bare = SheetSymbol { entries: vec![], ..s.clone() };
    let paths: Vec<(&str, u32)> = paths.iter().map(|(p, k)| (p.as_str(), *k)).collect();
    let n = crate::sch::sheet_symbol_node(project, &crate::sch::Page::of_height(pg.flip), uuid, &s.name, file, &bare, &paths);
    let n = crate::save::merge::identified(n, uuid);
    let painted = |n: Node, name: &str, c: Option<u32>| match (c, n.find(name).cloned()) {
        (Some(c), Some(l)) => crate::save::merge::with(n, crate::save::merge::with(l, colour(c))),
        _ => n,
    };
    painted(painted(n, "stroke", look.color), "fill", look.fill).children(s.entries.iter().map(|e| ids(pin(s, e, pg))))
}
