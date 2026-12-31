//! A pour cut up into tiles that are filled side by side and joined again. The cost of a polygon
//! operation grows faster than its size, and one operation keeps one thread busy, so a layer of a
//! big board takes many times longer in one go. The tiles are the leaves of a tree: the area is
//! halved wherever copper is crowded, and each half gets only the copper near it. They depend only
//! on what is poured, never on the number of threads, so a pour always comes out the same.

use crate::bury::{self, Cover, Covers, Piece};
use crate::cross::{self, Keep};
use crate::flat::{Cu, Geo};
use crate::geo::{self, Bounds, Contour, Ip, Shape, Shapes};
use crate::stitch::stitch;
use coppercraft_model::geom::{Coord, Point};
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, VecDeque};

/// A tile with more points of obstacles than this is halved,
const POINTS: usize = 5000;
/// as long as its halves are not narrower than this many margins, which are worked out twice.
const MARGINS: Coord = 4;
/// How often [`bare`] halves a tile, both ways, to look what covers it.
const CELLS: usize = 4;
/// More than rounding and approximated arcs ever reach.
const SLACK: Coord = 1000;
/// The least overlap, in square nanometres, that joins a spoke to the fill.
const TOUCH: f64 = 1e7;

/// Rings with more than `CROWD` points of tiny edges in one square of `SPOT` nanometres are thinned out.
const CROWD: usize = 800;
const SPOT: Coord = 500_000;

/// The most tracks taken as one.
const RUN: usize = 64;

/// Copper to keep a distance from.
pub struct Obstacle {
    /// Clean rings, outlines counter-clockwise and holes clockwise, or the line down a run of tracks.
    rings: Vec<Contour>,
    line: bool,
    grow: f64,
}

impl Obstacle {
    pub fn new(c: &Cu, gap: f64) -> Obstacle {
        Obstacle::of(&c.geo, gap)
    }

    /// One clean shape, as it is.
    pub fn shape(rings: geo::Shape) -> Obstacle {
        Obstacle { rings, line: false, grow: 0.0 }
    }

    pub fn of(geo: &Geo, gap: f64) -> Obstacle {
        let (rings, line, grow) = match geo {
            Geo::Cap(a, b, r) => (vec![vec![geo::ip(*a), geo::ip(*b)]], true, r + gap),
            Geo::Poly(rings) => (geo::clean(geo::polygon(rings)), false, gap),
        };
        Obstacle { rings, line, grow }
    }

    /// The copper `cuts`, each with its gap. Tracks that go on from one another make one obstacle: each
    /// on its own has round ends inside the next, and most of the work would go into those.
    pub fn all(cuts: &[(&Cu, f64)]) -> Vec<Obstacle> {
        let track = |i: usize| match cuts[i].0.geo {
            Geo::Cap(a, b, r) if a != b => Some((a, b, (r + cuts[i].1).to_bits())),
            _ => None,
        };
        let mut ends: HashMap<(u64, Point), Vec<usize>> = HashMap::new();
        for i in 0..cuts.len() {
            if let Some((a, b, grow)) = track(i) {
                [a, b].into_iter().for_each(|p| ends.entry((grow, p)).or_default().push(i));
            }
        }
        // Of what is round one point, as a via's pad and its hole, only the largest shapes anything.
        let round = |i: usize| match cuts[i].0.geo {
            Geo::Cap(a, b, r) if a == b => Some((a, r + cuts[i].1)),
            _ => None,
        };
        let mut largest: HashMap<Point, (f64, usize)> = HashMap::new();
        for i in 0..cuts.len() {
            if let Some((at, grow)) = round(i) {
                let most = largest.entry(at).or_insert((grow, i));
                if grow > most.0 {
                    *most = (grow, i);
                }
            }
        }
        let mut used: Vec<bool> = (0..cuts.len()).map(|i| round(i).is_some_and(|(at, _)| largest[&at].1 != i)).collect();
        let mut runs: Vec<(usize, Vec<Ip>)> = vec![];
        for i in 0..cuts.len() {
            if std::mem::replace(&mut used[i], true) {
                continue;
            }
            let Some((a, b, grow)) = track(i) else {
                runs.push((i, vec![]));
                continue;
            };
            let mut run = VecDeque::from([a, b]);
            for on in [true, false] {
                while run.len() <= RUN {
                    let end = if on { run[run.len() - 1] } else { run[0] };
                    // Where three meet, or the run closes, it ends.
                    let Some(&[p, q]) = ends.get(&(grow, end)).map(Vec::as_slice) else { break };
                    let Some(next) = [p, q].into_iter().find(|n| !used[*n]) else { break };
                    let Some((a, b, _)) = track(next) else { break };
                    used[next] = true;
                    let to = if a == end { b } else { a };
                    if on { run.push_back(to) } else { run.push_front(to) }
                }
            }
            runs.push((i, run.into_iter().map(geo::ip).collect()));
        }
        runs.into_par_iter().map(|(i, run)| {
            let one = Obstacle::new(cuts[i].0, cuts[i].1);
            if run.is_empty() { one } else { Obstacle { rings: vec![run], ..one } }
        }).collect()
    }

    fn tiny(&self) -> impl Iterator<Item = &Contour> {
        self.rings.iter().filter(|r| !self.line && self.grow > 0.0 && geo::tiny_edges(r, self.grow))
    }

    fn thin(&mut self) {
        if self.tiny().next().is_some() {
            self.rings = geo::clean(self.rings.iter().map(|r| geo::thinned(r)).collect());
            self.grow += geo::STRAY;
        }
    }

    /// Its rings, to be grown by `more` than its gap.
    fn rings(&self, spokes: bool, more: f64, tol: f64) -> impl Iterator<Item = Ring<'_>> {
        let grow = self.grow + more;
        let reach = (grow.max(0.0) + tol).ceil() as Coord + SLACK;
        let real = !self.line || self.grow > 0.0;
        self.rings.iter().filter(move |_| real).map(move |r| Ring { at: geo::bounds(r), points: Cow::Borrowed(&r[..]), line: self.line, grow, reach, only: self.rings.len() == 1, solid: self.line || self.rings.len() == 1 && geo::convex(r), spokes })
    }
}

/// Thins out the rings of tiny edges where they crowd, as in traced artwork. All else is cut exactly.
pub fn thin(obstacles: &mut [Obstacle]) {
    let mut spots: HashMap<(Coord, Coord), usize> = HashMap::new();
    for p in obstacles.iter().flat_map(Obstacle::tiny).flatten() {
        *spots.entry((p.x.div_euclid(SPOT), p.y.div_euclid(SPOT))).or_default() += 1;
    }
    if spots.values().any(|n| *n > CROWD) {
        obstacles.par_iter_mut().for_each(Obstacle::thin);
    }
}

/// One ring of an [`Obstacle`], or what of it matters to a tile.
#[derive(Clone)]
struct Ring<'a> {
    at: Bounds,
    points: Cow<'a, [Ip]>,
    line: bool,
    grow: f64,
    reach: Coord,
    /// All of its obstacle, so it can go on its own.
    only: bool,
    /// Without dents, so it covers all between points that it covers.
    solid: bool,
    /// Round copper that joins through spokes: they cross it.
    spokes: bool,
}

impl<'a> Ring<'a> {
    /// What of it, grown, shapes the inside of `near`.
    fn within(&self, near: &Bounds) -> Option<Ring<'a>> {
        let wide = near.grow(self.reach);
        if !wide.meets(&self.at) {
            return None;
        }
        if self.line {
            // The box round a slanting track meets many tiles that the track is nowhere near.
            let mut near = self.points.windows(2).enumerate().filter(|(_, s)| wide.crossed(s[0], s[1])).map(|(i, _)| i);
            let first = near.next()?;
            let part = first..near.next_back().unwrap_or(first) + 2;
            let points = match &self.points {
                Cow::Borrowed(p) => Cow::Borrowed(&p[part]),
                Cow::Owned(p) => Cow::Owned(p[part].to_vec()),
            };
            return Some(Ring { at: geo::bounds(&points[..]), points, ..self.clone() });
        }
        if wide.has(self.at.lo) && wide.has(self.at.hi) {
            return Some(self.clone());
        }
        let points = match &self.points {
            Cow::Borrowed(p) => wide.keep(p),
            Cow::Owned(p) => Cow::Owned(wide.keep(p).into_owned()),
        };
        (points.len() > 2).then(|| Ring { at: geo::bounds(&points[..]), points, ..self.clone() })
    }

    /// Whether it, grown, may reach `near`. Quicker than [`Ring::within`].
    fn meets(&self, near: &Bounds) -> bool {
        let wide = near.grow(self.reach);
        wide.meets(&self.at) && (!self.line || self.points.windows(2).any(|s| wide.crossed(s[0], s[1])))
    }

    /// About how many points it has once grown.
    fn size(&self) -> usize {
        if self.line { 18 + 3 * self.points.len() } else { self.points.len() }
    }

    /// Whether it is seen to leave nothing of `near`.
    fn covers(&self, near: &Bounds) -> bool {
        if !self.line {
            let n = self.points.len();
            let wide = self.at.grow(self.grow as Coord);
            return self.solid && !self.spokes && wide.has(near.lo) && wide.has(near.hi) && near.contour().iter().all(|p| {
                (0..n).any(|i| geo::apart(self.points[i], self.points[(i + 1) % n], *p) <= self.grow) || geo::inside(std::slice::from_ref(&self.points.to_vec()), *p)
            });
        }
        !self.spokes && self.line && self.points.windows(2).any(|s| near.contour().iter().all(|p| geo::apart(s[0], s[1], *p) <= self.grow))
    }

    fn grown(&self, tol: f64) -> Contour {
        match &self.points[..] {
            [a, b] if self.line && a == b => geo::circle((a.x as f64, a.y as f64), self.grow, tol),
            p if self.line => geo::offset(&p.iter().chain(p[1..p.len() - 1].iter().rev()).copied().collect::<Vec<_>>(), self.grow, tol, true),
            p if self.grow > 0.0 => geo::offset(p, self.grow, tol, true),
            p => p.to_vec(),
        }
    }
}

/// A pad or via that joins through spokes.
pub struct Relief {
    pub gap: Obstacle,
    pub bars: Vec<Contour>,
}

/// The rings that shape `near`, without those that are buried under others: where tracks lie side by
/// side most of them are, and cutting costs as much as all their crossings.
fn bare<'a>(near: &Bounds, rings: &[Ring<'a>]) -> Vec<Ring<'a>> {
    let loose: Vec<usize> = (0..rings.len()).filter(|i| rings[*i].only && !rings[*i].spokes).collect();
    if loose.len() < 3 {
        return rings.to_vec();
    }
    let mut keep: Vec<bool> = rings.iter().map(|r| !r.only || r.spokes).collect();
    look(near, rings, &loose, CELLS, &mut keep);
    rings.iter().zip(keep).filter(|(_, keep)| *keep).map(|(r, _)| r.clone()).collect()
}

/// The `rings` grown, without what of them is outside `near` or under a larger one.
fn uncovered(near: &Bounds, rings: &[Ring], tol: f64) -> Vec<Contour> {
    let far = 1 << 40;
    let mut covers: Vec<Cover> = [
        Bounds { lo: Ip::new(-far, -far), hi: Ip::new(near.lo.x, far) }, Bounds { lo: Ip::new(near.hi.x, -far), hi: Ip::new(far, far) },
        Bounds { lo: Ip::new(-far, -far), hi: Ip::new(far, near.lo.y) }, Bounds { lo: Ip::new(-far, near.hi.y), hi: Ip::new(far, far) },
    ].map(|at| Cover { rank: 0, at, what: Piece::Box }).into();
    let size = |r: &Ring| { let (d, g) = (r.at, 2.0 * r.grow.max(0.0)); ((d.hi.x - d.lo.x) as f64 + g) * ((d.hi.y - d.lo.y) as f64 + g) };
    let mut order: Vec<(f64, &Ring)> = rings.iter().map(|r| (size(r), r)).collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (i, (_, r)) in order.iter().enumerate() {
        // A little less than it is, for rounding.
        let grow = r.grow - 1.0;
        let wide = grow.floor() as Coord;
        if grow <= 0.0 {
            continue;
        }
        if r.line {
            covers.extend(r.points.windows(2).map(|s| Cover { rank: i + 1, at: geo::bounds(s).grow(wide), what: Piece::Line(s[0], s[1], grow) }));
        } else if r.solid {
            covers.push(Cover { rank: i + 1, at: r.at.grow(wide), what: Piece::Ring(&r.points, grow) });
        }
    }
    let covers = Covers::of(covers, *near);
    order.iter().enumerate().map(|(i, (_, r))| bury::trim(r.grown(tol), i + 1, r.solid && (!r.line || r.points.len() == 2), r.only, &covers)).filter(|c| c.len() > 2).collect()
}

/// Marks the `loose` rings that matter in `cell`: one that covers it, or in the smallest cells all.
fn look(cell: &Bounds, rings: &[Ring], loose: &[usize], deeper: usize, keep: &mut [bool]) {
    let near: Vec<usize> = loose.iter().copied().filter(|i| rings[*i].meets(cell)).collect();
    let covers = |i: &&usize| rings[**i].covers(cell);
    if let Some(i) = near.iter().filter(|i| keep[**i]).find(covers).or_else(|| near.iter().find(covers)) {
        keep[*i] = true;
    } else if deeper == 0 || near.iter().all(|i| keep[*i]) {
        near.iter().for_each(|i| keep[*i] = true);
    } else {
        let mid = Ip::new((cell.lo.x + cell.hi.x) / 2, (cell.lo.y + cell.hi.y) / 2);
        for (x, u) in [(cell.lo.x, mid.x), (mid.x, cell.hi.x)] {
            for (y, v) in [(cell.lo.y, mid.y), (mid.y, cell.hi.y)] {
                look(&Bounds { lo: Ip::new(x, y), hi: Ip::new(u, v) }, rings, &near, deeper - 1, keep);
            }
        }
    }
}

/// Halves the tile `at`, with the obstacles round it, until none is crowded.
fn split<'a>(at: Bounds, rings: Vec<Ring<'a>>, margin: Coord) -> Vec<(Bounds, Vec<Ring<'a>>)> {
    let (w, h) = (at.hi.x - at.lo.x, at.hi.y - at.lo.y);
    if rings.iter().map(Ring::size).sum::<usize>() <= POINTS || w.max(h) < 2 * MARGINS * margin {
        return vec![(at, rings)];
    }
    let (mut a, mut b) = (at, at);
    if w >= h {
        a.hi.x = at.lo.x + w / 2;
        b.lo.x = a.hi.x;
    } else {
        a.hi.y = at.lo.y + h / 2;
        b.lo.y = a.hi.y;
    }
    let half = |at: Bounds| {
        let near = at.grow(margin);
        split(at, rings.iter().filter_map(|r| r.within(&near)).collect(), margin)
    };
    let (mut a, b) = rayon::join(|| half(a), || half(b));
    a.extend(b);
    a
}

/// The lines between tiles.
struct Seams {
    xs: BTreeSet<Coord>,
    ys: BTreeSet<Coord>,
}

impl Seams {
    fn between(tiles: &[Tile], all: &Bounds) -> Seams {
        let mut s = Seams { xs: tiles.iter().flat_map(|t| [t.at.lo.x, t.at.hi.x]).collect(), ys: tiles.iter().flat_map(|t| [t.at.lo.y, t.at.hi.y]).collect() };
        s.xs.retain(|x| *x != all.lo.x && *x != all.hi.x);
        s.ys.retain(|y| *y != all.lo.y && *y != all.hi.y);
        s
    }

    /// Whether `p` may be on a line between two tiles.
    fn have(&self, p: Ip) -> bool {
        self.xs.contains(&p.x) || self.ys.contains(&p.y)
    }

    /// The tiles' shapes as those of the whole.
    fn join(&self, tiles: Vec<Shapes>) -> Shapes {
        if self.xs.is_empty() && self.ys.is_empty() {
            return tiles.into_iter().next().unwrap_or_default();
        }
        let touches = |c: &Contour| c.iter().any(|p| self.have(*p));
        let (mut whole, mut cut, mut holes): (Shapes, Vec<Contour>, Vec<Shape>) = (vec![], vec![], vec![]);
        for sh in tiles.into_iter().flatten() {
            if !sh.first().is_some_and(touches) {
                whole.push(sh);
                continue;
            }
            let (at, inside): (Vec<_>, Vec<_>) = sh.into_iter().partition(touches);
            cut.extend(at);
            if !inside.is_empty() {
                holes.push(inside);
            }
        }
        let line = |p: Ip, q: Ip| match (p.x == q.x && self.xs.contains(&p.x), p.y == q.y && self.ys.contains(&p.y)) {
            (true, _) => Some((true, p.x)),
            (_, true) => Some((false, p.y)),
            _ => None,
        };
        let mut joined = stitch(&cut, line).map_or_else(|| geo::union(&cut), cross::shapes);
        for c in joined.iter_mut().flatten() {
            self.straighten(c);
        }
        joined.retain_mut(|sh| {
            let outer = sh.first().is_some_and(|c| c.len() > 2);
            sh.retain(|c| c.len() > 2);
            outer
        });
        // The holes that no seam cuts, all those of a tile's shape in the same joined one.
        let boxes: Vec<Bounds> = joined.iter().map(|sh| geo::bounds(&sh[0])).collect();
        let homes: Vec<Option<usize>> = holes.par_iter().map(|hs| {
            let b = geo::bounds(hs.iter().flatten());
            let mut at = (0..joined.len()).filter(|i| boxes[*i].has(b.lo) && boxes[*i].has(b.hi));
            let first = at.next()?;
            let Some(second) = at.next() else { return Some(first) };
            let all: Vec<usize> = [first, second].into_iter().chain(at).collect();
            hs.iter().flatten().take(8).find_map(|p| all.iter().copied().find(|i| geo::inside(&joined[*i], *p)))
        }).collect();
        for (home, hs) in homes.into_iter().zip(holes) {
            if let Some(i) = home {
                joined[i].extend(hs);
            }
        }
        whole.extend(joined);
        whole
    }

    /// Drops the points a seam left on what was one line, give or take rounding.
    fn straighten(&self, c: &mut Contour) {
        let mut out: Contour = Vec::with_capacity(c.len());
        for i in 0..c.len() {
            let (p, next) = (c[i], c[(i + 1) % c.len()]);
            let Some(prev) = out.last().copied().or(c.last().copied()) else { return };
            if !(self.have(p) && geo::on_line(prev, p, next, 2.0)) {
                out.push(p);
            }
        }
        *c = out;
    }
}

/// What one tile makes of the pour.
struct Tile {
    at: Bounds,
    /// The fill in `reach`: the tile and the spokes that start in it.
    fill: Shapes,
    reach: Bounds,
    spokes: Vec<Contour>,
}

/// `allowed` less the obstacles and the gaps of the reliefs, without what is narrower than twice
/// `half`, and with the spokes that reach copper.
///
/// Dropping what is narrow takes shrinking the fill by `half` and growing it again. Obstacles grown by
/// `half` more, in an area shrunk by it, leave the shrunk fill at once: cutting the fill itself first
/// would cost as much again, and holding the regrown one against it more than both.
pub fn fill(allowed: &Shapes, obstacles: &[Obstacle], reliefs: &[Relief], half: f64, tol: f64) -> Shapes {
    let rings: Vec<(Bounds, &Contour)> = allowed.iter().flatten().map(|c| (geo::bounds(c), c)).collect();
    if rings.is_empty() {
        return vec![];
    }
    let all = geo::bounds(rings.iter().flat_map(|(b, _)| [&b.lo, &b.hi]));
    let margin = 2 * (half + tol).ceil() as Coord + SLACK;
    let more = if half > 0.0 { half + geo::ROUND } else { 0.0 };
    let every: Vec<Ring> = obstacles.iter().flat_map(|o| o.rings(false, more, tol)).chain(reliefs.iter().flat_map(|r| r.gap.rings(true, more, tol))).collect();
    let round = |near: &Bounds| every.iter().filter_map(|r| r.within(near)).collect::<Vec<_>>();
    let parts = split(all, round(&all.grow(margin)), margin);
    // Each spoke, with its box and the place that says which tile has it.
    let bars: Vec<(&Contour, Bounds, Ip)> = reliefs.iter().flat_map(|r| &r.bars).map(|c| {
        let b = geo::bounds(c).grow(SLACK);
        (c, b, Ip::new(((b.lo.x + b.hi.x) / 2).clamp(all.lo.x, all.hi.x), ((b.lo.y + b.hi.y) / 2).clamp(all.lo.y, all.hi.y)))
    }).collect();
    let one = |(at, mut nearby): (Bounds, Vec<Ring>)| -> Option<Tile> {
        // The last tiles have the points on the far edges too; which one has a start is all that counts.
        let last = Ip::new(at.hi.x - i64::from(at.hi.x != all.hi.x), at.hi.y - i64::from(at.hi.y != all.hi.y));
        let own = Bounds { lo: at.lo, hi: last };
        let mine: Vec<(&Contour, &Bounds)> = bars.iter().filter(|(.., p)| own.has(*p)).map(|(c, b, _)| (*c, b)).collect();
        let reach = mine.iter().fold(at, |a, (_, b)| a.join(b));
        let near = reach.grow(margin);
        if reach != at {
            nearby = round(&near);
        }
        let area: Vec<Contour> = rings.iter().filter(|(b, _)| near.meets(b)).map(|(_, c)| near.keep(&c[..]).into_owned()).filter(|c| c.len() > 2).collect();
        if area.is_empty() {
            return None;
        }
        let beyond = near.around(&all.join(&near).grow(SLACK));
        let cut: Vec<Contour> = beyond.into_iter().chain(uncovered(&near, &bare(&near, &nearby), tol)).collect();
        let fill = if half > 0.0 {
            let area: Vec<Contour> = area.iter().map(|c| geo::offset(c, half, tol, false)).collect();
            let narrowed = cross::sure(&area, &cut, Keep::Less, false, &near);
            let regrown: Vec<Contour> = narrowed.iter().map(|c| geo::regrown(c, half, tol)).collect();
            cross::shapes(cross::sure(&regrown, &[reach.contour()], Keep::Both, true, &reach))
        } else {
            // The area winds round each place once, so what is cut, wound the other way, leaves none.
            let cut: Vec<Contour> = cut.into_iter().map(|mut c| { c.reverse(); c }).collect();
            cross::shapes(cross::sure(area.iter().chain(&cut), &[reach.contour()], Keep::Both, true, &near))
        };
        let spokes = mine.into_iter().flat_map(|(bar, at)| {
            let gaps: Vec<Contour> = nearby.iter().filter(|r| !r.spokes && at.grow(r.reach).meets(&r.at)).filter_map(|r| Ring { grow: r.grow - more, ..r.clone() }.within(at)).filter(|r| !r.line || r.grow > 0.0).map(|r| r.grown(tol)).collect();
            let here: Vec<Contour> = area.iter().map(|c| at.keep(c).into_owned()).filter(|c| c.len() > 2).collect();
            let inside = cross::sure([bar], &here, Keep::Both, false, at);
            let piece = if gaps.is_empty() { inside } else { cross::sure(&inside, &gaps, Keep::Less, false, at) };
            // One that only runs along the fill's edge overlaps it by the rounding.
            let close: Vec<Contour> = fill.iter().filter(|sh| sh.first().is_some_and(|c| geo::bounds(c).meets(at))).flatten().filter(|c| geo::bounds(*c).meets(at)).map(|c| at.keep(c).into_owned()).filter(|c| c.len() > 2).collect();
            let joins = geo::area(&cross::sure(&piece, &close, Keep::Both, false, at)) > TOUCH;
            piece.into_iter().filter(move |_| joins)
        }).collect();
        Some(Tile { at, fill, reach, spokes })
    };
    let tiles: Vec<Tile> = parts.into_par_iter().filter_map(one).collect();
    let spokes: Vec<(Bounds, &Contour)> = tiles.iter().flat_map(|t| &t.spokes).map(|c| (geo::bounds(c), c)).collect();
    let done = tiles.par_iter().map(|t| {
        let near: Vec<&Contour> = spokes.iter().filter(|(b, _)| b.meets(&t.at)).map(|(_, c)| *c).collect();
        if near.is_empty() && t.at == t.reach {
            return t.fill.clone();
        }
        cross::shapes(cross::sure(t.fill.iter().flatten().chain(near), &[t.at.contour()], Keep::Both, true, &t.at))
    }).collect();
    Seams::between(&tiles, &all).join(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_overlay::core::fill_rule::FillRule::NonZero;
    use i_overlay::core::overlay_rule::OverlayRule;

    #[test]
    fn crowded_tracks_leave_the_same_copper_as_cut_in_one_go() {
        let at = |x: i64, y: i64| Ip::new(x * 1000, y * 1000);
        // Buses of slanting and level tracks that bury each other, and pads between them.
        let mut obstacles = vec![];
        for i in 0..400i64 {
            let (x, y) = (i * 7919 % 20_000, i * 6101 % 20_000);
            let long = 2000 + i * 37 % 6000;
            obstacles.push(Obstacle { rings: vec![vec![at(x, y), at(x + long, y + long * (i % 3))]], line: true, grow: 300_000.0 });
            let bus = i % 100 * 90;
            obstacles.push(Obstacle { rings: vec![vec![at(1000 + bus, 1000), at(9000 + bus, 9000)]], line: true, grow: 400_000.0 });
            obstacles.push(Obstacle { rings: vec![vec![at(y, x), at(y + 250, x), at(y + 250, x + 400), at(y, x + 400)]], line: false, grow: 100_000.0 });
        }
        let area = vec![vec![Bounds { lo: at(0, 0), hi: at(20_000, 20_000) }.contour()]];
        let all: Vec<Contour> = obstacles.iter().flat_map(|o| o.rings(false, 0.0, 5000.0).map(|r| r.grown(5000.0)).collect::<Vec<_>>()).collect();
        let whole = geo::combine(area.iter().flatten(), &all, OverlayRule::Difference, NonZero);
        let tiled = fill(&area, &obstacles, &[], 0.0, 5000.0);
        assert!(whole.len() > 20, "{} pieces", whole.len());
        assert_eq!(whole.len(), tiled.len());
        assert!(geo::open(&geo::op(&whole, &tiled, OverlayRule::Xor), 5.0, 1.0).is_empty());
    }
}
