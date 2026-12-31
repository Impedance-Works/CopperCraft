//! What is drawn over what on a sheet that both sides changed. A sheet draws in list order, which
//! only shows where one item hides another.

use coppercraft_altium_import::writeback::Cover;
use coppercraft_model::sch::{Item, Sheet};
use coppercraft_model::{Id, Shared};
use std::collections::{BTreeSet, HashMap, HashSet};

type Covers = HashMap<Id, Cover>;

/// Whether two of `a` that show it are the other way round in `b`, which has the same items.
fn differ(a: &[Id], b: &[Id], covers: &Covers) -> bool {
    if a == b {
        return false;
    }
    let at: HashMap<Id, usize> = b.iter().enumerate().map(|(k, i)| (*i, k)).collect();
    a.iter().enumerate().any(|(n, top)| a[..n].iter().any(|low| at[low] > at[top] && covers[low].meets(&covers[top])))
}

/// The items of each of `sheets` that are in all of them, in its order.
fn common<const N: usize>(sheets: [&Sheet; N]) -> [Vec<Id>; N] {
    let ids = sheets.map(|s| s.items.iter().map(|i| i.id).collect::<HashSet<Id>>());
    sheets.map(|s| s.items.iter().map(|i| i.id).filter(|i| ids.iter().all(|v| v.contains(i))).collect())
}

fn covers<'a>(items: impl Iterator<Item = &'a Shared<Item>>) -> Covers {
    items.map(|i| (i.id, Cover::of(i))).collect()
}

/// Whether it shows that `b` has the items it shares with `a` in another order.
pub(crate) fn restacked(a: &Sheet, b: &Sheet) -> bool {
    let [was, is] = common([a, b]);
    was != is && differ(&was, &is, &covers(b.items.iter()))
}

/// The items of `ours` and `theirs` from the undermost to the topmost, or `None` when no order has
/// every two that one side turned round the way that side has them.
pub(crate) fn joined([base, ours, theirs]: [&Sheet; 3]) -> Option<Vec<Id>> {
    let orders = common([base, ours, theirs]);
    let [was, here, there] = &orders;
    // Each item where it will be: as here when it was changed here.
    let old: HashMap<Id, &Shared<Item>> = base.items.iter().map(|i| (i.id, i)).collect();
    let covers = covers(theirs.items.iter().chain(ours.items.iter().filter(|i| old.get(&i.id).is_none_or(|b| b != i) || !there.contains(&i.id))));
    let [by_us, by_them] = [here, there].map(|v| differ(was, v, &covers));
    let [mine, its] = [ours, theirs].map(|s| s.items.iter().map(|i| i.id).collect::<Vec<Id>>());
    if by_us && by_them && differ(here, there, &covers) {
        let mut all = turned(&orders, &covers)?;
        put_in(&mut all, &mine, &covers);
        put_in(&mut all, &its, &covers);
        return Some(all);
    }
    let (mut all, second) = if by_us || here != was && !by_them { (mine, its) } else { (its, mine) };
    put_in(&mut all, &second, &covers);
    Some(all)
}

/// The items of `was` with each two that hide each other the way round that `here` or `there`
/// turned them, and otherwise as near to `here` as that allows. `None` when they go in a circle.
fn turned([was, here, there]: &[Vec<Id>; 3], covers: &Covers) -> Option<Vec<Id>> {
    let [before, theirs] = [was, there].map(|v| v.iter().enumerate().map(|(k, i)| (*i, k)).collect::<HashMap<Id, usize>>());
    let (mut above, mut below) = (vec![vec![]; here.len()], vec![0_usize; here.len()]);
    for (n, top) in here.iter().enumerate() {
        for (k, low) in here[..n].iter().enumerate().filter(|(_, low)| covers[*low].meets(&covers[top])) {
            // Turned there alone: it was as it is here, and is not so there.
            let (under, over) = if before[low] < before[top] && theirs[low] > theirs[top] { (n, k) } else { (k, n) };
            above[under].push(over);
            below[over] += 1;
        }
    }
    let mut free: BTreeSet<usize> = (0..here.len()).filter(|k| below[*k] == 0).collect();
    let mut all = Vec::with_capacity(here.len());
    while let Some(k) = free.pop_first() {
        all.push(here[k]);
        for o in &above[k] {
            below[*o] -= 1;
            if below[*o] == 0 {
                free.insert(*o);
            }
        }
    }
    (all.len() == here.len()).then_some(all)
}

/// Put what only `second` has into `all`: right above what it lies on there, over all it hides or
/// lies on, also when that went up, and else under all that hides it.
fn put_in(all: &mut Vec<Id>, second: &[Id], covers: &Covers) {
    let level: HashMap<Id, usize> = second.iter().enumerate().map(|(k, i)| (*i, k)).collect();
    let has: HashSet<Id> = all.iter().copied().collect();
    for (n, i) in second.iter().enumerate().filter(|(_, i)| !has.contains(i)) {
        let (mut on, mut over, mut under) = (0, 0, all.len());
        for (k, x) in all.iter().enumerate() {
            let Some(l) = level.get(x) else { continue };
            if n > 0 && second[n - 1] == *x {
                on = k + 1;
            }
            if covers[i].meets(&covers[x]) {
                if *l < n { over = k + 1 } else { under = under.min(k) }
            }
        }
        all.insert(on.min(under).max(over), *i);
    }
}
