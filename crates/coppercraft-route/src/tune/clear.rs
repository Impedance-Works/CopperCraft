//! Whether the bumps of a tuning pattern keep clear of what is beside them.

use super::shape::CHORD;
use super::{Path, Piece, Seg, off_line, own, straight, touching};
use crate::index::{Field, Gaps, Index, Key, Ob};
use coppercraft_drc::world::{Info, Shape, distance};
use coppercraft_geom::{Coord, Point, Rect};
use coppercraft_model::pcb::{Board, NetId};
use coppercraft_model::rules::ObjectKind;
use std::cell::OnceCell;

/// How much nearer to other copper whole nanometres may bring a piece than the track it replaces
/// was. With [`CHORD`] that is a tenth of what the rule check lets pass.
const ROUNDING: Coord = 10;

/// The bumps of `path` as lines with their width, arcs as chords.
pub(super) fn bumps_of<'a>(s: &'a Seg, path: &'a [Piece]) -> impl Iterator<Item = Planned> + 'a {
    path.iter().filter(move |p| !straight(s, p)).flat_map(move |p| {
        p.chords(CHORD).windows(2).map(|w| (s.layer, w[0], w[1], s.width)).collect::<Vec<_>>()
    })
}

/// A bump already chosen for another stretch: its layer, ends and width.
pub(super) type Planned = (usize, Point, Point, Coord);

/// The bumps of `path` keep the clearance from those already planned (which the index, made from
/// the board as it was, does not have; on one net the DRC would say nothing if they touched).
pub(super) fn apart(board: &Board, ix: &Index, s: &Seg, net: NetId, path: &[Piece], planned: &[Planned]) -> bool {
    let info = ix.world.info(board, ObjectKind::Track, Some(net), Some(s.layer), None);
    let gap = ix.world.clearance(&info, &info).max(1) as f64;
    bumps_of(s, path).all(|(_, a, b, width)| {
        let new = Shape::capsule(a, b, width);
        planned.iter().filter(|q| q.0 == s.layer).all(|&(_, c, d, w)| distance(&new, &Shape::capsule(c, d, w)).0 >= gap)
    })
}

/// The path keeps clear of everything but its own net (and the track `skip`, which moves too).
/// Its bumps (the parts off the track's line) keep clear of the net's own copper too, and whatever
/// touched the track still touches what is left of the straight line.
pub(super) fn clear(board: &Board, ix: &Index, s: &Seg, net: NetId, skip: Option<usize>, path: &[Piece]) -> bool {
    clear_as(board, ix, (s, net, skip), path, &Was::default())
}

/// The copper a path takes the place of.
#[derive(Default)]
pub(super) struct Was {
    /// Its lines, arcs as chords.
    pub lines: Vec<(Point, Point)>,
    /// The other net of its differential pair, and the gap their rule asks for.
    pub mate: Option<(NetId, Coord)>,
    /// Bumps may touch the copper of their own net that the old copper touched. That can be a
    /// short cut, so the length has to be checked after.
    pub meets: bool,
    /// A trombone's legs may touch same-net copper at the joint they start or end on.
    pub trombone: bool,
    /// What the rules say about the track, once looked up.
    pub info: OnceCell<Info>,
    pub gaps: Gaps,
}

/// [`clear`], but where the copper that `was` there was too close to something, the path may be
/// as close to it. Bumps keep the gap of a differential pair to its other net as well.
pub(super) fn clear_as(board: &Board, ix: &Index, at: (&Seg, NetId, Option<usize>), path: &[Piece], was: &Was) -> bool {
    keeps(board, ix, at, path, was, true)
}

/// [`clear_as`] for the bumps of `path` alone.
pub(super) fn clear_bumps(board: &Board, ix: &Index, at: (&Seg, NetId, Option<usize>), path: &[Piece], was: &Was) -> bool {
    keeps(board, ix, at, path, was, false)
}

fn keeps(board: &Board, ix: &Index, (s, net, skip): (&Seg, NetId, Option<usize>), path: &[Piece], was: &Was, whole: bool) -> bool {
    let info = was.info.get_or_init(|| ix.world.info(board, ObjectKind::Track, Some(net), Some(s.layer), None));
    let moving = |o: &Ob| skip.is_some() && o.src == skip;
    let field = || {
        let mut f = Field::new(ix, s.layer, s.width - 2 * ROUNDING, info, Some(net), &moving, &[]);
        f.gaps = was.gaps.clone();
        f
    };
    let f = field();
    let mine = own(s, net);
    let mut bumps = field();
    bumps.own = Some(&mine);
    let fits = |f: &Field, a: Point, b: Point| if was.lines.is_empty() { f.clear(a, b) } else { f.hits(a, b).into_iter().all(|k| no_worse(ix, s, net, (a, b), k, was)) };
    let from_mate = |a: Point, b: Point| was.mate.is_none_or(|(mate, gap)| {
        let new = Shape::capsule(a, b, s.width);
        ix.near(s.layer, Rect::new(a, b).inflate(s.width / 2 + gap)).all(|i| {
            let o = &ix.obs[i];
            o.net != Some(mate) || o.src.is_none() || moving(o) || distance(&new, &o.shape).0 >= (gap - 2 * ROUNDING) as f64 || no_worse(ix, s, net, (a, b), Key::Ob(i), was)
        })
    });
    let end = |p: Point| Shape::capsule(p, p, s.width);
    // An arc is no further from the line between its ends than its middle is.
    let free = |p: &Piece| matches!(p, Piece::Arc(a) if was.mate.is_none() && a.sweep.abs() <= 180.0
        && bumps.clear_wide(a.start_point(), a.end_point(), (a.radius as f64 * (1.0 - (a.sweep.to_radians() / 2.0).cos())).ceil() as Coord + 1));
    path.iter().filter(|p| !free(p)).all(|p| bumps_of(s, std::slice::from_ref(p)).all(|(_, a, b, _)| fits(&bumps, a, b) && from_mate(a, b)))
        && (!whole || path.iter().all(|p| if let Piece::Line(a, b) = p && straight(s, p) { fits(&f, *a, *b) } else { true }))
        && (!whole || touching(ix, s, net).all(|o| {
            path.iter().any(|p| matches!(p, Piece::Line(a, b) if straight(s, p) && distance(&Shape::capsule(*a, *b, s.width), &o.shape).0 < 0.5))
                // Bumps that start right at an end leave the end where it is.
                || !was.lines.is_empty() && [s.a, s.b].iter().any(|p| distance(&end(*p), &o.shape).0 < 0.5)
        }))
}

/// Whether the copper `was` came as close to obstacle `k` as the line `at` does, no further from
/// `at` than a track width. Copper of another net it touched excuses nothing. Its straight part
/// does not excuse touching copper of its own net, but right at its ends, at a trombone's joint
/// or when it [`Was::meets`].
fn no_worse(ix: &Index, s: &Seg, net: NetId, at: (Point, Point), k: Key, was: &Was) -> bool {
    let Key::Ob(k) = k else { return false };
    let o = &ix.obs[k];
    let new = Shape::capsule(at.0, at.1, s.width);
    let (d, hit) = distance(&new, &o.shape);
    // Near a bend a bump may meet the next piece where the two meet anyway.
    let at_end = was.meets || [s.a, s.b].iter().any(|e| at.0.distance(*e).max(at.1.distance(*e)) <= s.width as f64);
    // A trombone leg that starts or ends at a joint, and the arc rounding it onto straight track
    // there, may meet the same-net copper the old track met at that joint. The contact itself must
    // stay at the joint, and an arc's chord must be local, so a long chord passing near it cannot
    // touch the same-net copper further along.
    let end = |e: Point| Shape::capsule(e, e, s.width);
    let at_joint = was.trombone && o.net == Some(net) && [s.a, s.b].iter().any(|e| {
        distance(&end(*e), &o.shape).0 <= ROUNDING as f64
            && distance(&end(*e), &new).0 <= ROUNDING as f64
            && hit.distance(*e) <= s.width as f64
            && (at.0.distance(*e).min(at.1.distance(*e)) <= ROUNDING as f64 || at.0.distance(*e).max(at.1.distance(*e)) <= 2.0 * s.width as f64)
    });
    let had: Vec<(Shape, f64)> = was.lines.iter().filter(|(a, b)| o.net != Some(net) || d > 0.0 || at_end || at_joint || off_line(s, *a) || off_line(s, *b)).map(|&(a, b)| Shape::capsule(a, b, s.width)).map(|old| { let d = distance(&old, &o.shape).0; (old, d) }).collect();
    let touches = |d: f64| d <= 0.0 && o.net != Some(net);
    !touches(d) && !had.iter().any(|h| touches(h.1)) && had.iter().any(|(old, h)| *h <= d + ROUNDING as f64 && distance(old, &new).0 < s.width as f64)
}

/// The copper of `path` as the lines [`clear_as`] compares with.
pub(super) fn lines(path: &Path) -> Vec<(Point, Point)> {
    path.iter().flat_map(|p| p.chords(CHORD).windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()).collect()
}
