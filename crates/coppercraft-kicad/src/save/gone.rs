//! What a save takes out of the files. An object that KiCad added after the import looks just like
//! one that was deleted here, so each of them is named.

use super::board::{Key, key};
use super::compare::describe;
use super::shift::alike;
use coppercraft_model::pcb::{Board, Component, Item};
use std::collections::{HashMap, HashSet};

/// The first of each KiCad object in `was` that is in neither `now` nor `again`.
fn objects<'a, T>(was: &[&'a T], now: &[&T], again: &[&T], id: impl Fn(&T) -> Option<String>) -> Vec<&'a T> {
    let mut seen: HashSet<String> = now.iter().chain(again).filter_map(|t| id(t)).collect();
    was.iter().copied().filter(|t| id(t).is_some_and(|k| seen.insert(k))).collect()
}

fn items<'a>(was: &[&'a Item], now: &[&Item], again: &[&Item]) -> Vec<&'a Item> {
    let mut out = objects(was, now, again, |i| Some(key(&i.origin)?.0));
    // KiCad gives its teardrops no id.
    let loose = |i: &&&Item| key(&i.origin).is_none();
    let here: Vec<&&Item> = now.iter().chain(again).filter(loose).collect();
    out.extend(was.iter().filter(loose).copied().filter(|i| !here.iter().any(|h| alike(&h.kind, &i.kind))));
    out
}

fn on(b: &Board) -> Vec<&Item> {
    b.items.iter().map(|i| &**i).collect()
}

fn parts(b: &Board) -> Vec<&Component> {
    b.components.iter().map(|c| &**c).collect()
}

fn of(c: &Component) -> Vec<&Item> {
    c.footprint.items.iter().collect()
}

fn by_id(b: &Board) -> HashMap<Key, &Component> {
    b.components.iter().filter_map(|c| Some((key(&c.origin)?, &**c))).collect()
}

/// What is in the board `was` and not in the design's `now`, nor in the file, read `again`.
pub(super) fn from_board(was: &Board, now: &Board, again: &Board) -> Vec<String> {
    let mut out: Vec<String> = items(&on(was), &on(now), &on(again)).into_iter().map(describe).collect();
    let name = |c: &Component| if c.designator.is_empty() { c.footprint.name.clone() } else { c.designator.clone() };
    out.extend(objects(&parts(was), &parts(now), &parts(again), |c| Some(key(&c.origin)?.0)).into_iter().map(|c| format!("part {}", name(c))));
    let (here, there) = (by_id(now), by_id(again));
    for c in &was.components {
        let Some(k) = key(&c.origin) else { continue };
        let (Some(n), Some(a)) = (here.get(&k), there.get(&k)) else { continue };
        out.extend(items(&of(c), &of(n), &of(a)).into_iter().map(|i| format!("{}: {}", name(c), describe(i))));
        let has = |c: &Component, name: &str| c.params.iter().any(|p| p.name == name && !p.value.is_empty());
        out.extend(c.params.iter().filter(|p| !p.value.is_empty() && !has(n, &p.name) && !has(a, &p.name)).map(|p| format!("{}: parameter {}", name(c), p.name)));
    }
    let edges = |b: &Board| b.outline.len() + b.cutouts.iter().map(Vec::len).sum::<usize>();
    let less = edges(was).saturating_sub(edges(now).max(edges(again)));
    if less > 0 {
        out.push(format!("board shape: {less} of its lines and arcs"));
    }
    out
}
