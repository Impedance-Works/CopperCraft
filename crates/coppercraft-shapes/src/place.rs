use coppercraft_geom::{Arc, Placement, Point, Polygon};
use coppercraft_model::pcb::{Component, Text};

/// Where an object's own coordinates land on the board: a footprint's under its part's placement,
/// a free object's as they are.
#[derive(Clone, Copy)]
pub struct Place<'a>(pub Option<Placement>, Option<&'a Component>);

impl<'a> Place<'a> {
    /// For objects placed straight on the board.
    pub const FREE: Place<'static> = Place(None, None);

    /// For the objects of a part placed at `p`.
    pub fn at(p: Placement) -> Self {
        Place(Some(p), None)
    }

    pub fn of(comp: &'a Component) -> Self {
        Place(Some(comp.placement.xf()), Some(comp))
    }

    pub fn p(&self, p: Point) -> Point {
        self.0.map_or(p, |pl| pl.apply(p))
    }

    /// On a bottom-side part, whose objects land on the opposite layers.
    pub fn mirror(&self) -> bool {
        self.0.is_some_and(|p| p.mirror)
    }

    pub fn angle(&self, a: f64) -> f64 {
        self.0.map_or(a, |p| p.angle(a))
    }

    pub fn arc(&self, a: &Arc) -> Arc {
        match self.0 {
            None => *a,
            Some(pl) => Arc { centre: pl.apply(a.centre), radius: a.radius, start: pl.angle(a.start), sweep: if pl.mirror { -a.sweep } else { a.sweep } },
        }
    }

    pub fn ring(&self, r: &[Point]) -> Vec<Point> {
        r.iter().map(|p| self.p(*p)).collect()
    }

    pub fn polygon(&self, g: &Polygon) -> Polygon {
        Polygon { outline: self.ring(&g.outline), holes: g.holes.iter().map(|h| self.ring(h)).collect() }
    }

    /// The text with a part's special strings as their values
    /// ([`coppercraft_model::part_text::special_boxed`]), still in its own coordinates.
    pub fn words(&self, t: &Text) -> Text {
        Text { text: self.1.map_or_else(|| t.text.clone(), |c| coppercraft_model::part_text::special_boxed(c, &t.text, t.text_box.is_some())), ..t.clone() }
    }

    /// The words of the text as they land, still on its own layer (see [`crate::font::placed_text`]).
    pub fn text(&self, t: &Text) -> Text {
        let t = self.words(t);
        self.0.map_or_else(|| t.clone(), |pl| crate::font::placed_text(&t, &pl))
    }
}
