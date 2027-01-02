//! What is drawn over what: a sheet and a SchDoc both draw in list order. The records of a SchDoc
//! keep theirs, with new ones on top, so a changed order is named where it shows.

use super::sch::named;
use coppercraft_model::frame::item_box;
use coppercraft_model::geom::Rect;
use coppercraft_model::sch::{Item, Kind, Shape, label_rect};

fn filled(s: &Shape) -> bool {
    matches!(s, Shape::Rect { filled: true, .. } | Shape::RoundRect { filled: true, .. } | Shape::Polygon { filled: true, .. } | Shape::Ellipse { filled: true, .. })
}

/// Where `i` hides what is under it. A part does so with its filled shapes, not its pins.
fn hides(i: &Item) -> Rect {
    match &i.kind {
        Kind::Shape(s) if filled(s) && !i.style.hollow => s.bbox(),
        Kind::Component(c) => c.symbol.shapes.iter().filter(|s| filled(s)).map(Shape::bbox).flat_map(|r| [r.min, r.max]).map(|q| c.placement.apply(q)).collect(),
        Kind::Port(_) | Kind::SheetSymbol(_) | Kind::HarnessConnector(_) | Kind::TextFrame(_) | Kind::Image(_) => item_box(i),
        _ => Rect::EMPTY,
    }
}

/// All of `i`.
pub(super) fn area(i: &Item) -> Rect {
    match &i.kind {
        Kind::Text(t) | Kind::Shape(Shape::Text(t)) => label_rect(&t.place()),
        Kind::Shape(s) => s.bbox(),
        _ => item_box(i),
    }
}

/// More than their edges meet.
fn overlap(a: &Rect, b: &Rect) -> bool {
    !a.is_empty() && !b.is_empty() && a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
}

/// What an item covers of a sheet: all of it, and where it hides what is under it.
pub struct Cover {
    all: Rect,
    hides: Rect,
}

impl Cover {
    #[must_use]
    pub fn of(i: &Item) -> Cover {
        Cover { all: area(i), hides: hides(i) }
    }

    /// Whether it shows which of the two is drawn first.
    #[must_use]
    pub fn meets(&self, other: &Cover) -> bool {
        overlap(&self.hides, &other.all) || overlap(&other.hides, &self.all)
    }
}

/// Each two of `items` (undermost first) that hide each other the other way round in the file, where
/// `at` says how far up an item lies: `None` is a new one, on top of all that were there.
pub(super) fn changed(items: &[impl std::ops::Deref<Target = Item>], at: impl Fn(usize, &Item) -> Option<usize>) -> Vec<String> {
    let place: Vec<(bool, usize)> = items.iter().enumerate().map(|(n, i)| at(n, i).map_or((true, n), |k| (false, k))).collect();
    if place.is_sorted() {
        return vec![];
    }
    let all: Vec<Cover> = items.iter().map(|i| Cover::of(i)).collect();
    let mut found = vec![];
    for (n, top) in all.iter().enumerate() {
        for (k, low) in all[..n].iter().enumerate() {
            if place[k] > place[n] && top.meets(low) {
                found.push(format!("{} over {}", named(&items[n]), named(&items[k])));
            }
        }
    }
    found
}
