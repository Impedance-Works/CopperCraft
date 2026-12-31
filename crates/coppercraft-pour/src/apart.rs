//! Pours saved before a connect rule's values for pads and vias apart were read. Their stamps are
//! those of the plain values alone. A fill that came from Altium has the right joins all the same
//! and stays up to date; one poured here by the plain values has the wrong ones and does not.

use super::*;

/// How many pads and vias to look at: one version made the whole fill, so a few tell which.
const LOOK: usize = 200;
/// Joins whose copper differs by less than this are the same.
const THIN: f64 = 20_000.0;

/// `board` with only the plain values of its connect rules, as those versions read them. None
/// when no polygon connect rule has others.
pub(crate) fn before(board: &Board) -> Option<Board> {
    of_kind(&board.rules, &RuleKind::PolygonConnect).iter().any(|r| r.is_apart()).then(|| {
        let mut b = board.clone();
        b.rules = b.rules.iter().map(Rule::plain).collect();
        b
    })
}

/// A board as [`before`] gives it, ready to stamp its pours.
pub(crate) struct Before<'a> {
    book: Book<'a>,
    s: Settings,
}

impl<'a> Before<'a> {
    pub fn of(board: &'a Board) -> Before<'a> {
        Before { book: Book::of(board), s: Settings::from_board(board) }
    }

    /// Whether the pour at item index `idx` has had nothing change since such a version stamped it,
    /// with `order` for its place, and has the joins that `book` and `s` ask for.
    pub(crate) fn holds(&self, book: &Book, idx: usize, order: u32, s: &Settings, cu: &Layered) -> bool {
        let Kind::Pour(p) = &book.board.items[idx].kind else { return false };
        let plane = book.copper.pos(p.layer).is_none_or(|l| matches!(book.copper.0[l], Layer::Plane(_)));
        !plane && p.poured != 0 && stamp_as(&self.book, idx, order, &p.fill, &self.s, cu, false) == Some(p.poured) && !self.joins(book, idx, s, cu)
    }

    /// Whether the fill joins its net's pads and vias by the plain values where `book` has others.
    fn joins(&self, book: &Book, idx: usize, s: &Settings, cu: &Layered) -> bool {
        let item = &book.board.items[idx];
        let Kind::Pour(p) = &item.kind else { return false };
        let (Some(net), Some(layer)) = (p.net.or(item.net), book.copper.pos(p.layer)) else { return false };
        let (was_s, s) = (self.s.with_pour(&p.settings), s.with_pour(&p.settings));
        let tol = s.tolerance.max(100) as f64;
        let near = Near::new(&p.outline, &s, s.clearance, &book.connect);
        let own = cu.layer(layer).iter().filter(|(c, at)| c.net == Some(net) && matches!(c.role, Role::Pad | Role::Via) && !c.drilled && near.holds_box(*at)).map(|x| x.0);
        let changed: Vec<(Shapes, Shapes, Shapes)> = own.filter_map(|c| {
            let (was, now) = (connection_for(&self.book, c, &was_s, &p.settings), connection_for(book, c, &s, &p.settings));
            if was == now {
                return None;
            }
            let (a, b) = (gap(c, was, s.clearance, tol), gap(c, now, s.clearance, tol));
            let only = |x: &Shapes, y: &Shapes| geo::open(&geo::op(x, y, OverlayRule::Difference), THIN / 2.0, tol);
            let (reach, mut rim, mut inner) = (reach(was, s.clearance), vec![], vec![]);
            c.geo.grown(reach + 100_000.0, tol, &mut rim);
            c.geo.grown(reach, tol, &mut inner);
            Some((only(&a, &b), only(&b, &a), geo::op(&geo::union(&rim), &geo::union(&inner), OverlayRule::Difference)))
        }).take(LOOK).collect();
        let boxes: Vec<Contour> = changed.iter().map(|x| geo::bounds([&x.0, &x.1, &x.2].into_iter().flatten().flatten().flatten()).contour()).collect();
        let fill: Shapes = p.fill.iter().map(|f| geo::polygon(&std::iter::once(&f.outline).chain(&f.holes).cloned().collect::<Vec<_>>())).collect();
        let copper: Vec<_> = geo::op(&fill, &geo::union(&boxes), OverlayRule::Intersect)
            .into_iter().map(|sh| (geo::bounds(sh.iter().flatten()), sh)).collect();
        // How much of `x` is copper. None when there is no such place.
        let filled = |x: &Shapes| {
            let all: f64 = x.iter().map(geo::area).sum();
            let b = geo::bounds(x.iter().flatten().flatten());
            let here: Shapes = copper.iter().filter(|(r, _)| all > 0.0 && r.meets(&b)).map(|(_, sh)| sh.clone()).collect();
            (all > 0.0).then(|| geo::op(x, &here, OverlayRule::Intersect).iter().map(geo::area).sum::<f64>() / all)
        };
        // Copper in a gap there should be, or a gap with copper all round it where there should be none.
        changed.iter().any(|(was, now, rim)| filled(now).is_some_and(|f| f > 0.5) || filled(was).is_some_and(|f| f < 0.1) && filled(rim).is_some_and(|f| f > 0.5))
    }
}

/// How far from a pad or via its gap in the fill ends.
fn reach(how: Connect, clearance: Coord) -> f64 {
    match how {
        Connect::Direct => 0.0,
        Connect::None => clearance as f64,
        Connect::Relief { air_gap, .. } => air_gap as f64,
    }
}

/// The gap round `c` in the fill, less its spokes.
fn gap(c: &Cu, how: Connect, clearance: Coord, tol: f64) -> Shapes {
    let (mut outer, mut taken) = (vec![], vec![]);
    c.geo.grown(reach(how, clearance), tol, &mut outer);
    c.geo.grown(0.0, tol, &mut taken);
    if let Connect::Relief { spokes, angle, conductor_width, air_gap } = how {
        taken.extend(spoke_bars(c, angle, spokes, air_gap as f64, conductor_width as f64, |_| c.at));
    }
    geo::op(&geo::union(&outer), &geo::union(&taken), OverlayRule::Difference)
}
