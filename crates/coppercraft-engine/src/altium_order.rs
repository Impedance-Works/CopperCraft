//! What is drawn over what on a sheet that both sides changed. A sheet draws in list order.

use coppercraft_model::sch::Sheet;
use coppercraft_model::Id;
use std::collections::{HashMap, HashSet};

/// The items of `ours` and `theirs` from the undermost to the topmost, or `None` when both sides
/// restacked what was there before, each in another way.
pub(crate) fn joined([base, ours, theirs]: [&Sheet; 3]) -> Option<Vec<Id>> {
    let ids = |s: &Sheet| s.items.iter().map(|i| i.id).collect::<Vec<Id>>();
    let (b, o, t) = (ids(base), ids(ours), ids(theirs));
    let [in_b, in_o, in_t] = [&b, &o, &t].map(|v| v.iter().copied().collect::<HashSet<Id>>());
    let old = |v: &[Id]| v.iter().copied().filter(|i| in_b.contains(i) && in_o.contains(i) && in_t.contains(i)).collect::<Vec<Id>>();
    let (was, here, there) = (old(&b), old(&o), old(&t));
    let (first, second) = if here == was || here == there { (t, o) } else if there == was { (o, t) } else { return None };
    // What only the other side has goes right above what it lies on there.
    let has: HashSet<Id> = first.iter().copied().collect();
    let mut above: HashMap<Option<Id>, Vec<Id>> = HashMap::new();
    let mut under = None;
    for i in second {
        if has.contains(&i) {
            under = Some(i);
        } else {
            above.entry(under).or_default().push(i);
        }
    }
    let mut all = above.remove(&None).unwrap_or_default();
    for i in first {
        all.push(i);
        all.extend(above.remove(&Some(i)).unwrap_or_default());
    }
    Some(all)
}
