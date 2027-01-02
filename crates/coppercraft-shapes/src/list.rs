use crate::{Copper, Place, Removed, Shape, hole_ends};
use coppercraft_geom::Point;
use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, Kind, Layer, NetId, Pad, PadShape, RegionKind, Text, Via};

/// What a piece on a copper layer is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Copper,
    Pad,
    Via,
    /// A drilled hole, on every layer it goes through; `true` when plated.
    Hole(bool),
    /// Removes pour without clearance (a polygon cutout).
    Cutout,
    /// A keep-out: removes pour with clearance whatever its net.
    KeepOut,
}

impl Role {
    /// The layer of a line, an area or a pour and what it is there; none for a board cutout and for
    /// all else. Whatever is drawn on the KeepOut layer is a keep-out.
    pub fn drawn(kind: &Kind) -> Option<(Layer, Role)> {
        let (layer, role) = match kind {
            Kind::Region { kind: RegionKind::BoardCutout, .. } => return None,
            Kind::Region { layer, kind: RegionKind::Cutout, .. } => (*layer, Role::Cutout),
            Kind::Region { layer, kind: RegionKind::KeepOut, .. } => (*layer, Role::KeepOut),
            Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } | Kind::Region { layer, .. } => (*layer, Role::Copper),
            Kind::Pour(p) => (p.layer, Role::Copper),
            _ => return None,
        };
        Some((layer, if layer == Layer::KeepOut { Role::KeepOut } else { role }))
    }
}

/// What a piece covers, on the board.
pub enum Cover<'a> {
    Shape(Shape),
    /// A pad's shape and size on the piece's layer, round [`Piece::at`] at [`Piece::angle`]:
    /// [`crate::pad_outline`] makes points of it.
    Pad(PadShape, Point),
    /// Text with its special strings filled in, in its own coordinates, and where those land.
    Text(Text, Place<'a>),
}

/// One shape of a board object and the copper layers it has it on.
pub struct Piece<'a> {
    /// Copper positions on the board, never none.
    pub on: &'a [usize],
    pub net: Option<NetId>,
    pub role: Role,
    pub cover: Cover<'a>,
    /// Centre of a pad or via and the pad's angle, also for their holes; zero for all else.
    pub at: Point,
    pub angle: f64,
    /// A pad or via with no ring of its own here: on an internal plane, on a layer the via's ring
    /// is removed from (`cover` is then its barrel), or a pad its non-plated hole takes all of.
    pub bare: bool,
    /// Index in [`Board::components`] of the part it belongs to, if any.
    pub component: Option<usize>,
    /// Index of the object in the part's footprint, else in [`Board::items`].
    pub index: usize,
}

/// The object whose pieces are listed.
#[derive(Clone, Copy)]
struct Owner<'a> {
    id: Id,
    net: Option<NetId>,
    place: Place<'a>,
    /// Its part, and that part's index.
    part: Option<(Id, usize)>,
    index: usize,
}

impl<'a> Owner<'a> {
    fn piece<'b>(&self, on: &'b [usize], role: Role, cover: Cover<'b>) -> Piece<'b>
    where
        'a: 'b,
    {
        Piece { on, net: self.net, role, cover, at: Point::ZERO, angle: 0.0, bare: false, component: self.part.map(|p| p.1), index: self.index }
    }
}

struct List<'a, W, F> {
    copper: &'a Copper,
    removed: Removed<'a>,
    /// Every position wanted.
    all: Vec<usize>,
    want: W,
    out: F,
}

/// Gives `out` everything the board has on the copper positions that `want` picks: free objects in
/// item order, then each part's, with what is on several layers given once. Bottom-side parts are
/// flipped, a blind or buried via is on its own layers only, a pad has the shape its stack has on
/// each layer, and a pad removed from a layer leaves just its hole there. `copper` is the board's.
///
/// Nothing is kept, and an object on no wanted layer costs next to nothing.
pub fn each_piece<'a>(board: &'a Board, copper: &'a Copper, want: impl Fn(usize) -> bool, out: impl FnMut(Piece)) {
    let mut list = List { copper, removed: Removed::of(board), all: (0..copper.count()).filter(|l| want(*l)).collect(), want, out };
    for (index, item) in board.items.iter().enumerate() {
        list.object(&item.kind, &Owner { id: item.id, net: item.net, place: Place::FREE, part: None, index });
    }
    for (c, comp) in board.components.iter().enumerate() {
        for (index, item) in comp.footprint.items.iter().enumerate() {
            list.object(&item.kind, &Owner { id: item.id, net: item.net, place: Place::of(comp), part: Some((comp.id, c)), index });
        }
    }
}

impl<W: Fn(usize) -> bool, F: FnMut(Piece)> List<'_, W, F> {
    /// The wanted positions of an object on layer `l`.
    fn on(&self, l: Layer, place: Place) -> Vec<usize> {
        let mut on = self.copper.targets(l, place.mirror());
        on.retain(|p| (self.want)(*p));
        on
    }

    fn object(&mut self, kind: &Kind, of: &Owner) {
        if let Some((layer, role)) = Role::drawn(kind) {
            let on = self.drawn_on(layer, of.place);
            if on.is_empty() {
                return;
            }
            if let Kind::Pour(p) = kind {
                for g in p.fill.iter() {
                    (self.out)(Piece { net: p.net.or(of.net), ..of.piece(&on, role, Cover::Shape(Shape::Area(of.place.polygon(g)))) });
                }
            } else if let Some((_, shape)) = Shape::of(kind, of.place) {
                (self.out)(of.piece(&on, role, Cover::Shape(shape)));
            }
            return;
        }
        match kind {
            Kind::Via(v) => self.via(v, of),
            Kind::Pad(p) => self.pad(p, of),
            Kind::Text(t) if t.layer.is_copper() => {
                let on = self.on(t.layer, of.place);
                if !on.is_empty() {
                    (self.out)(of.piece(&on, Role::Copper, Cover::Text(of.place.words(t), of.place)));
                }
            }
            // The lines, arcs and text a copper dimension plots.
            Kind::Dimension(d) if d.layer.is_copper() => match of.place.0 {
                Some(pl) => {
                    let free = Owner { place: Place::FREE, ..*of };
                    d.placed(&pl, self.copper.count()).shapes().iter().for_each(|k| self.object(k, &free));
                }
                None => d.shapes().iter().for_each(|k| self.object(k, of)),
            },
            _ => {}
        }
    }

    /// [`List::on`], with the KeepOut layer as every copper layer.
    fn drawn_on(&self, l: Layer, place: Place) -> Vec<usize> {
        if l == Layer::KeepOut { self.all.clone() } else { self.on(l, place) }
    }

    fn via(&mut self, v: &Via, of: &Owner) {
        let at = of.place.p(v.at);
        let round = |width| Cover::Shape(Shape::Line(at, at, width));
        let span = self.copper.via(v, of.place);
        // A blind or buried via is drilled through its own layers only; one that names a layer the
        // stack does not have counts as drilled through all.
        let (a, b) = span.unwrap_or((0, self.copper.count() - 1));
        let on: Vec<usize> = self.all.iter().copied().filter(|l| (a..=b).contains(l)).collect();
        if on.is_empty() {
            return;
        }
        if span.is_some() {
            let removed = self.removed.item(of.id);
            for l in &on {
                let layer = self.copper.0[*l];
                let barrel = removed.contains(&layer);
                let size = if barrel { v.hole } else { v.diameter };
                (self.out)(Piece { at, bare: barrel || matches!(layer, Layer::Plane(_)), ..of.piece(&[*l], Role::Via, round(size)) });
            }
        }
        (self.out)(Piece { at, ..of.piece(&on, Role::Hole(true), round(v.hole)) });
    }

    fn pad(&mut self, pad: &Pad, of: &Owner) {
        let (at, angle, net) = (of.place.p(pad.at), of.place.angle(pad.angle), pad.net.or(of.net));
        let removed = self.removed.pad(of.id, of.part.map(|p| p.0), &pad.name);
        for on in self.copper.pad(pad, of.place).filter(|on| on.here) {
            let bare = !self.copper.has_pad(pad, &on, &[]);
            if (self.want)(on.at) && (bare || self.copper.has_pad(pad, &on, removed)) {
                (self.out)(Piece { net, at, angle, bare, ..of.piece(&[on.at], Role::Pad, Cover::Pad(on.shape, on.size)) });
            }
        }
        if let Some(h) = &pad.hole && !self.all.is_empty() {
            let (a, b) = hole_ends(at, angle, h);
            (self.out)(Piece { net, at, angle, ..of.piece(&self.all, Role::Hole(h.plated), Cover::Shape(Shape::Line(a, b, h.diameter))) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::dimension::{DimKind, Dimension};
    use coppercraft_model::geom::{Placement, mm, pt};
    use coppercraft_model::pcb::{Component, Footprint, Item};

    fn copper(board: &Board) -> Vec<String> {
        let mut out = vec![];
        each_piece(board, &Copper::of(board), |_| true, |p| {
            let cover = match &p.cover {
                Cover::Shape(Shape::Line(a, b, w)) => format!("{a:?} {b:?} {w}"),
                Cover::Shape(Shape::Arc(a, w)) => format!("{a:?} {w}"),
                Cover::Shape(Shape::Area(g)) => format!("{g:?}"),
                Cover::Text(t, _) => format!("{t:?}"),
                _ => "other".into(),
            };
            out.push(format!("{:?} {cover}", p.on));
        });
        out.sort();
        out
    }

    #[test]
    fn a_copper_dimension_in_a_part_covers_what_the_same_one_on_the_board_does() {
        let dim = Dimension::new(DimKind::Linear, Layer::Copper(0), vec![pt(0, 0), pt(6_000_000, 0)]);
        let item = |d: Dimension| Item { id: Id(0), origin: None, net: None, kind: Kind::Dimension(d) };
        for (rotation, mirror) in [(180.0, false), (30.0, true)] {
            let placement = Placement { at: pt(mm(10.0), mm(10.0)), rotation, mirror };
            let part = Component { part: Default::default(), id: Id(1), origin: None, designator: "D1".into(), placement: coppercraft_model::geom::BoardPlacement::from_xf(placement), footprint: Footprint { name: "D".into(), items: vec![item(dim.clone())], ..Default::default() }, params: vec![], unique_id: String::new(), locked: false };
            let in_part = Board { components: vec![part.into()], ..Default::default() };
            let free = Board { items: vec![item(dim.placed(&placement, in_part.flip())).into()], ..Default::default() };
            assert!(!copper(&free).is_empty(), "the dimension covers nothing");
            assert_eq!(copper(&in_part), copper(&free), "turned {rotation}, bottom {mirror}");
        }
    }
}
