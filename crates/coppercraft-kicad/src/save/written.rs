//! What a save called the things it wrote. They get those KiCad ids here too, so that the next save
//! finds them in the files and leaves them as they are.

use super::board::{Key, key};
use super::compare::said;
use super::item::{Log, Own};
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Component, Kind};
use coppercraft_model::{Id, Origin, Project};
use std::collections::HashMap;

/// What the design is told after a save.
#[derive(Debug, Clone, Default)]
pub struct Written {
    /// The KiCad object of each thing that the save wrote as one new object.
    from: HashMap<Own, Origin>,
    /// The field texts that start elsewhere with new words, as KiCad keeps their middle: what each says, where
    /// it was and where it is.
    fields: HashMap<Own, (String, Point, Point)>,
}

fn at(k: &Kind) -> Option<Point> {
    if let Kind::Text(t) = k { Some(t.at) } else { None }
}

/// Where the things of `all` come from, by their KiCad objects.
fn by_key<'a>(all: impl Iterator<Item = &'a Option<Origin>>) -> HashMap<Key, &'a Origin> {
    all.filter_map(|o| Some((key(o)?, o.as_ref()?))).collect()
}

impl Written {
    /// `board` and `sheets` have what was written of `now`, and `again` is the files as they are now.
    pub(super) fn new(board: &Log, sheets: &Log, now: &Project, again: &Project) -> Written {
        let mut out = HashMap::new();
        let on_sheets = by_key(again.sheets.iter().flat_map(|s| s.items.iter()).map(|i| &i.origin));
        for (own, ids) in &sheets.placed {
            if let Some(o) = ids.first().and_then(|id| on_sheets.get(&(id.clone(), 0))) {
                out.insert(*own, (*o).clone());
            }
        }
        let Some(b) = again.boards.first() else { return Written { from: out, ..Written::default() } };
        let items = by_key(b.items.iter().map(|i| &i.origin));
        let parts = by_key(b.components.iter().map(|c| &c.origin));
        let inside = by_key(b.components.iter().flat_map(|c| c.footprint.items.iter()).map(|i| &i.origin));
        for (own, ids) in &board.placed {
            // What is several objects there is not one of them. A part comes after what is in it.
            let last = ids.last().map(|id| (id.clone(), 0));
            let of = |all: &HashMap<Key, &Origin>| last.as_ref().and_then(|k| all.get(k)).map(|o| (*o).clone());
            let found = match own.0 {
                Some(_) => of(&inside).filter(|_| ids.len() == 1),
                None => of(&parts).or_else(|| of(&items).filter(|_| ids.len() == 1)),
            };
            if let Some(o) = found {
                out.insert(*own, o);
            }
        }
        let mut fields = HashMap::new();
        let texts: HashMap<Key, (&Component, &coppercraft_model::pcb::Item)> = b.components.iter().flat_map(|c| c.footprint.items.iter().filter_map(move |i| Some((key(&i.origin)?, (&**c, i))))).collect();
        for c in now.boards.first().iter().flat_map(|b| b.components.iter()) {
            for i in &c.footprint.items {
                let own = (Some(c.id), i.id);
                let (Some(says), Some((part, there))) = (said(c, i), key(&i.origin).or_else(|| key(&out.get(&own).cloned())).and_then(|k| texts.get(&k))) else { continue };
                if let (Some(a), Some(b)) = (at(&i.kind), at(&there.kind)) && a != b && said(part, there) == Some(says) {
                    fields.insert(own, (says.to_string(), a, b));
                }
            }
        }
        Written { from: out, fields }
    }

    /// The other KiCad object that a thing is now.
    fn other(&self, within: Option<Id>, id: Id, now: &Option<Origin>) -> Option<Origin> {
        self.from.get(&(within, id)).filter(|o| now.as_ref() != Some(*o)).cloned()
    }

    /// Tell the things of `p` which KiCad objects they are now.
    pub fn tell(&self, p: &mut Project) {
        for s in &mut p.sheets {
            for at in 0..s.items.len() {
                if let Some(o) = self.other(None, s.items[at].id, &s.items[at].origin) {
                    s.items[at].origin = Some(o);
                }
            }
        }
        // The files have one board.
        let Some(b) = p.boards.first_mut() else { return };
        for at in 0..b.items.len() {
            if let Some(o) = self.other(None, b.items[at].id, &b.items[at].origin) {
                b.items[at].origin = Some(o);
            }
        }
        for at in 0..b.components.len() {
            let id = b.components[at].id;
            if let Some(o) = self.other(None, id, &b.components[at].origin) {
                b.components[at].origin = Some(o);
            }
            for k in 0..b.components[at].footprint.items.len() {
                let i = &b.components[at].footprint.items[k];
                if let Some(o) = self.other(Some(id), i.id, &i.origin) {
                    b.components[at].footprint.items[k].origin = Some(o);
                }
                let c = &b.components[at];
                let i = &c.footprint.items[k];
                let to = self.fields.get(&(Some(id), i.id)).filter(|(says, was, _)| said(c, i) == Some(says) && self::at(&i.kind) == Some(*was)).map(|f| f.2);
                if let Some(to) = to && let Kind::Text(t) = &mut b.components[at].footprint.items[k].kind {
                    t.at = to;
                }
            }
        }
    }
}
