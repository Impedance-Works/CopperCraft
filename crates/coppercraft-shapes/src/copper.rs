use crate::{Place, covers};
use coppercraft_geom::Point;
use coppercraft_model::Id;
use coppercraft_model::copper;
use coppercraft_model::pcb::{Board, Layer, Pad, PadShape, Via};
use std::collections::HashMap;

/// A board's copper layers, top to bottom. A layer's place in the list is its position.
#[derive(Debug, Clone)]
pub struct Copper(pub Vec<Layer>);

/// What a pad has at one copper position.
pub struct PadOn {
    /// The position on the board, after a bottom-side part's flip.
    pub at: usize,
    /// The shape and size there: a pad can have others on its bottom side.
    pub shape: PadShape,
    pub size: Point,
    /// Whether the pad is on this layer at all. Its hole goes through the others too.
    pub here: bool,
}

impl Copper {
    pub fn of(board: &Board) -> Copper {
        Copper(copper::layers(board))
    }

    /// How many copper layers there are, never 0.
    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// The position of `l`: where the stack lists it, else by its number (a stack that lists an
    /// internal plane as `Plane` still has copper layer `i` in position `i`).
    pub fn pos(&self, l: Layer) -> Option<usize> {
        copper::position(&self.0, l)
    }

    /// The position an object at `pos` lands on: on a bottom-side part, counted from the bottom.
    pub fn flip(&self, pos: usize, mirror: bool) -> usize {
        if mirror { self.count() - 1 - pos } else { pos }
    }

    /// The name rule scopes know layer `l` by (`OnLayer('Top Layer')`), for an object on a
    /// bottom-side part when `mirror`: none when `l` is not copper.
    pub fn name(&self, l: Layer, mirror: bool) -> Option<String> {
        copper::name(&self.0, l, mirror)
    }

    /// The positions an object on layer `l` lands on: none when `l` is not copper.
    pub fn targets(&self, l: Layer, mirror: bool) -> Vec<usize> {
        match l {
            Layer::Copper(_) | Layer::Plane(_) => self.pos(l).map(|p| self.flip(p, mirror)).into_iter().collect(),
            Layer::MultiLayer => (0..self.count()).collect(),
            _ => vec![],
        }
    }

    /// 0 for the top position, 1 for the bottom one, none for an inner one.
    pub fn side(&self, pos: usize) -> Option<usize> {
        if pos == 0 {
            Some(0)
        } else if pos + 1 == self.count() {
            Some(1)
        } else {
            None
        }
    }

    /// The first and last positions a via joins, on the board: a via in a bottom-side part counts
    /// from the bottom, like the part's other copper. None when it uses a layer the stack does not
    /// have.
    pub fn via(&self, v: &Via, place: Place) -> Option<(usize, usize)> {
        let (a, b) = (self.flip(self.pos(v.from)?, place.mirror()), self.flip(self.pos(v.to)?, place.mirror()));
        Some((a.min(b), a.max(b)))
    }

    /// The positions a via is drilled between when it does not go right through: a blind or
    /// buried via.
    pub fn blind(&self, v: &Via, place: Place) -> Option<(u8, u8)> {
        let (a, b) = self.via(v, place)?;
        (!copper::through(&self.0, v)).then_some((a as u8, b as u8))
    }

    /// A pad on every copper position, in the footprint's own layer order.
    pub fn pad(&self, pad: &Pad, place: Place) -> impl Iterator<Item = PadOn> + use<> {
        let (n, on) = (self.count(), self.targets(pad.layer, false));
        let top = (pad.shape, pad.size);
        let (mid, bottom, mirror) = (pad.mid.unwrap_or(top), pad.bottom.unwrap_or(top), place.mirror());
        let inner = pad.mid_layers.clone();
        (0..n).map(move |p| {
            let at = if mirror { n - 1 - p } else { p };
            // A per-layer list is in board order, the inner layer after the top first.
            let own = if p > 0 && p + 1 < n { inner.as_ref().and_then(|v| v.get(at - 1).copied()) } else { None };
            let (shape, size) = if p + 1 == n && n > 1 { bottom } else if p > 0 { own.unwrap_or(mid) } else { top };
            PadOn { at, shape, size, here: on.contains(&p) }
        })
    }

    /// Whether `pad` has copper of its own at `on`, besides the barrel of a plated hole. It has
    /// none on an internal plane, on an inner layer its shape is `removed` from, or where a
    /// non-plated hole takes all of it.
    pub fn has_pad(&self, pad: &Pad, on: &PadOn, removed: &[Layer]) -> bool {
        let layer = self.0[on.at];
        let gone = matches!(layer, Layer::Plane(_)) || self.side(on.at).is_none() && removed.contains(&layer);
        on.here && !gone && !pad.hole.as_ref().is_some_and(|h| !h.plated && covers(h, on.size))
    }
}

/// The layers each via and pad has no shape on ([`Board::stripped`]), looked up by object.
pub struct Removed<'a>(HashMap<(Id, Option<&'a str>), &'a [Layer]>);

impl<'a> Removed<'a> {
    pub fn of(board: &'a Board) -> Removed<'a> {
        Removed(board.stripped.iter().map(|s| ((s.id, s.pad.as_deref()), &s.layers[..])).collect())
    }

    /// For a via, free or in a footprint, or a free pad.
    pub fn item(&self, id: Id) -> &'a [Layer] {
        self.0.get(&(id, None)).copied().unwrap_or_default()
    }

    /// For pad `name` of part `comp`, or free pad `id`.
    pub fn pad(&self, id: Id, comp: Option<Id>, name: &str) -> &'a [Layer] {
        comp.map_or_else(|| self.item(id), |c| self.0.get(&(c, Some(name))).copied().unwrap_or_default())
    }
}
