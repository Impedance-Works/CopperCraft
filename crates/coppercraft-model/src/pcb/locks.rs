//! Which board objects are locked.

use super::Board;
use crate::Id;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A board object (`id`) that is locked: moves and edits leave it where it is. Tracks, arcs, vias,
/// fills and pours can be locked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Locked {
    pub id: Id,
}

impl Board {
    /// Whether board object `id` is locked. In a loop over objects, ask [`Board::locked_ids`] once.
    pub fn is_locked(&self, id: Id) -> bool {
        self.locked.iter().any(|l| l.id == id)
    }

    /// The ids of the locked board objects.
    pub fn locked_ids(&self) -> HashSet<Id> {
        self.locked.iter().map(|l| l.id).collect()
    }

    /// Lock board object `id`, or unlock it.
    pub fn set_locked(&mut self, id: Id, on: bool) {
        self.set_locked_all(&[id], on);
    }

    /// Lock or unlock every object of `ids` in one pass.
    pub fn set_locked_all(&mut self, ids: &[Id], on: bool) {
        let ids: HashSet<Id> = ids.iter().copied().collect();
        self.locked.retain(|l| !ids.contains(&l.id));
        if on {
            self.locked.extend(ids.into_iter().map(|id| Locked { id }));
        }
        self.locked.sort_by_key(|l| l.id);
    }

    /// The locks of objects still on the board, in id order: what a file holds. A lock whose
    /// object was deleted is left out.
    pub fn live_locks(&self) -> Vec<Locked> {
        if self.locked.is_empty() {
            return vec![];
        }
        let placed = self.components.iter().flat_map(|c| &c.footprint.items);
        let here: HashSet<Id> = self.items.iter().chain(&self.shelved).map(|i| i.id).chain(placed.map(|i| i.id)).collect();
        let mut live: Vec<Locked> = self.locked.iter().filter(|l| here.contains(&l.id)).cloned().collect();
        live.sort_by_key(|l| l.id);
        live
    }
}
