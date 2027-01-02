//! Solder mask and paste openings go along with the copper they are over.

use crate::{Sel, Session};
use coppercraft_model::bare;
use std::collections::{BTreeMap, HashSet};

/// `items`, and the openings over the regions and fills among them that are not listed already.
pub(super) fn with_openings(s: &Session, mut items: Vec<Sel>) -> Vec<Sel> {
    let mut on: BTreeMap<usize, HashSet<u64>> = BTreeMap::new();
    for i in &items {
        if let Sel::Board { board, id } = *i {
            on.entry(board).or_default().insert(id);
        }
    }
    for (board, mut listed) in on {
        let Some(b) = s.project.boards.get(board) else { continue };
        let copper: Vec<_> = b.items.iter().map(|i| &**i).filter(|i| listed.contains(&i.id.0)).collect();
        for o in bare::openings_of(b, &copper) {
            if listed.insert(o.id.0) {
                items.push(Sel::Board { board, id: o.id.0 });
            }
        }
    }
    items
}
