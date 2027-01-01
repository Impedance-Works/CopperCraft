//! The schematic Selection Filter: which kinds of object clicks and box selection pick. Properties
//! shows it with nothing selected (`sheet_panel`).

use super::sel_filter::{self, on};
use super::Shell;
use crate::view;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::sch;
use std::sync::atomic::{AtomicU16, Ordering::Relaxed};

/// The Selection Filter buttons, in Altium's order. A bit of [`filter`] per button.
pub const OBJECTS: [&str; 12] = ["Components", "Wires", "Buses", "Sheet Symbols", "Sheet Entries", "Net Labels", "Parameters", "Ports", "Power Ports", "Texts", "Drawing Objects", "Other"];
pub const ALL: u16 = sel_filter::all(OBJECTS.len());
/// The "Sheet Entries" button.
const ENTRIES: usize = 4;
static FILTER: AtomicU16 = AtomicU16::new(ALL);

#[cfg(test)]
thread_local! {
    /// One test's own filter: [`FILTER`] is shared with the tests that run beside it.
    pub(super) static ONLY: std::cell::Cell<Option<u16>> = const { std::cell::Cell::new(None) };
}

/// The Selection Filter: bit `i` on means objects of `OBJECTS[i]` can be picked.
pub fn filter() -> u16 {
    #[cfg(test)]
    if let Some(f) = ONLY.get() {
        return f;
    }
    FILTER.load(Relaxed)
}

pub fn set_filter(f: u16) {
    FILTER.store(f, Relaxed);
}

/// Whether sheet entries can be picked.
pub fn entries_pickable() -> bool {
    on(filter(), ENTRIES)
}

/// The Selection Filter button a schematic item belongs to (an index into [`OBJECTS`]).
pub fn object_of(k: &sch::Kind) -> usize {
    use sch::Kind::*;
    match k {
        Component(_) => 0,
        Wire { .. } => 1,
        Bus { .. } | BusEntry { .. } => 2,
        SheetSymbol(_) => 3,
        NetLabel(_) => 5,
        ParameterSet(_) => 6,
        Port(_) => 7,
        PowerPort(_) => 8,
        Text(_) | TextFrame(_) => 9,
        Shape(_) | Image(_) => 10,
        Junction { .. } | NoErc { .. } | HarnessConnector(_) | SignalHarness { .. } | CompileMask { .. } | Blanket(_) => 11,
    }
}

/// The item at `q` that the filter `f` lets through.
pub fn pick(s: &sch::Sheet, q: Point, tol: Coord, f: u16, cache: &view::SheetCache) -> Option<u64> {
    view::pick_sheet_where_cached(s, q, tol, &|i| f == ALL || on(f, object_of(&i.kind)), cache)
}

/// Keep the ids of `ids` that the filter `f` lets through.
pub fn retain(s: &sch::Sheet, ids: &mut Vec<u64>, f: u16) {
    if f != ALL {
        ids.retain(|id| s.items.iter().find(|i| i.id.0 == *id).is_none_or(|i| on(f, object_of(&i.kind))));
    }
}

impl Shell {
    /// Dev hook from COPPERCRAFT_PANELS: `sf:off=Components+Ports` turns Selection Filter buttons off.
    pub(super) fn sf_dev(&mut self, arg: &str) {
        match arg.split_once('=') {
            Some(("off", list)) => {
                for name in list.split('+') {
                    if let Err(e) = sel_filter::turn_off(&OBJECTS, &FILTER, name) {
                        self.messages.push(format!("sf: {e}"));
                    }
                }
            }
            _ => self.messages.push(format!("sf: unknown dev hook {arg}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    #[test]
    fn the_filter_decides_what_a_click_or_box_can_pick() {
        let wire = sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind: sch::Kind::Wire { points: vec![pt(0, 0), pt(10_000_000, 0)], style: Default::default() } };
        let junction = sch::Item { id: coppercraft_model::Id(2), origin: None, style: Default::default(), kind: sch::Kind::Junction { at: pt(5_000_000, 0) } };
        let sheet = sch::Sheet { items: vec![wire.into(), junction.into()], ..Default::default() };
        let q = pt(5_000_000, 0);
        // Everything on: the junction wins on top of the wire.
        assert_eq!(pick(&sheet, q, 100_000, ALL, &Default::default()), Some(2));
        let only = |name: &str| 1u16 << OBJECTS.iter().position(|o| *o == name).unwrap();
        assert_eq!(pick(&sheet, q, 100_000, only("Wires"), &Default::default()), Some(1));
        assert_eq!(pick(&sheet, q, 100_000, only("Components"), &Default::default()), None);
        let mut ids = vec![1, 2];
        retain(&sheet, &mut ids, only("Other"));
        assert_eq!(ids, vec![2]);
    }
}
