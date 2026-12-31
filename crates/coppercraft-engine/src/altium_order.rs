//! What is drawn over what on a sheet that both sides changed. A sheet draws in list order, which
//! only shows where one item hides another.

use coppercraft_altium_import::writeback::Cover;
use coppercraft_model::sch::{Item, Sheet};
use coppercraft_model::{Id, Shared};
use std::collections::{HashMap, HashSet};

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

/// The items of `ours` and `theirs` from the undermost to the topmost, or `None` when both sides
/// restacked what was there before, each in another way.
pub(crate) fn joined([base, ours, theirs]: [&Sheet; 3]) -> Option<Vec<Id>> {
    let [was, here, there] = common([base, ours, theirs]);
    // Each item where it will be: as here when it was changed here.
    let old: HashMap<Id, &Shared<Item>> = base.items.iter().map(|i| (i.id, i)).collect();
    let covers = covers(theirs.items.iter().chain(ours.items.iter().filter(|i| old.get(&i.id).is_none_or(|b| b != i) || !there.contains(&i.id))));
    let [by_us, by_them] = [&here, &there].map(|v| differ(&was, v, &covers));
    if by_us && by_them && differ(&here, &there, &covers) {
        return None;
    }
    let ids = |s: &Sheet| s.items.iter().map(|i| i.id).collect::<Vec<Id>>();
    let (mut all, second) = if by_us || here != was && !by_them { (ids(ours), ids(theirs)) } else { (ids(theirs), ids(ours)) };
    // What only the other side has goes right above what it lies on there: also when that went up
    // or down, it is still over all it hides and under all that hides it.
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
    Some(all)
}
