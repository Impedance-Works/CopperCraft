//! Where the two tracks of a pair come together: from two pads, vias or track ends of any spacing
//! to a point where both run side by side at the pair's gap, in each direction that has room.

use crate::index::{Field, Index, Ob, Wall};
use crate::pair_ends::mid;
use crate::pair_gap::{Line, holds, of_path};
use crate::pair_shape::{SQUARE, along, clean, half_pitch, step, unit};
use crate::shove::length;
use crate::{Corner, search};
use coppercraft_drc::Info;
use coppercraft_drc::world::Shape;
use coppercraft_geom::{Coord, Point, pt};
use coppercraft_model::pcb::NetId;

/// The eight directions a track runs in.
pub(crate) const COMPASS: [(i64, i64); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

/// The copper of one layer as the two tracks of a pair see it.
pub(crate) struct Lane<'a> {
    pub ix: &'a Index,
    pub layer: usize,
    pub width: Coord,
    pub gap: Coord,
    /// What the rules see of each net's track here, positive first.
    pub infos: [&'a Info; 2],
    pub nets: [NetId; 2],
    pub skip: &'a dyn Fn(&Ob) -> bool,
    pub walls: &'a [Wall],
    /// How far the straight pieces an arc is checked as may fall inside it.
    pub sag: Coord,
    /// The least gap between the two where they run side by side, as DRC wants it; 0 for none.
    pub least: Coord,
    /// The tracks each net has on this layer already.
    pub laid: &'a [Vec<Line>; 2],
}

impl<'a> Lane<'a> {
    /// The field of one of the two tracks.
    pub fn track<'b>(&'b self, side: usize, walls: &'b [Wall]) -> Field<'b> {
        Field::new(self.ix, self.layer, self.width, self.infos[side], Some(self.nets[side]), self.skip, walls)
    }

    pub fn wall(&self, side: usize, path: &[Point]) -> impl Iterator<Item = Wall> + '_ {
        self.wide_wall(side, path, 0)
    }

    /// One of the two tracks as a wall for the other, `more` wider on each side.
    pub fn wide_wall(&self, side: usize, path: &[Point], more: Coord) -> impl Iterator<Item = Wall> + '_ {
        let list: Vec<_> = path.windows(2).map(|w| Shape::capsule(w[0], w[1], self.width + 2 * more)).collect();
        list.into_iter().map(move |shape| Wall { layer: Some(self.layer), shape, info: self.infos[side].clone(), net: Some(self.nets[side]) })
    }

    /// The two tracks keep the pair's own gap, from each other and from what is there already.
    pub fn apart(&self, tracks: &[Vec<Line>; 2]) -> bool {
        let [a, b] = tracks;
        holds(a, b, self.least) && holds(a, &self.laid[1], self.least) && holds(b, &self.laid[0], self.least)
    }

    /// True when both paths keep clear of everything and of each other. The first `done` segments
    /// of each are known to.
    pub fn clear(&self, paths: [&[Point]; 2], done: [usize; 2]) -> bool {
        // The two are concentric by construction: the straight pieces of their arcs may be that much nearer.
        let with = |side: usize, path: &[Point]| self.walls.iter().cloned().chain(self.wide_wall(side, path, -self.sag)).collect::<Vec<_>>();
        let before = with(1, &paths[1][..paths[1].len().min(done[1] + 1)]);
        let all = with(0, paths[0]);
        let free = |i: usize, f: Field| paths[i].windows(2).skip(done[i]).all(|w| f.clear(w[0], w[1]));
        free(0, self.track(0, &before)) && free(1, self.track(1, &all))
    }
}

/// One way for a pair to leave two pads, vias or track ends.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Lead {
    /// Where the two are together, and a little further on: the first two centreline points.
    pub g: Point,
    pub e: Point,
    /// Looking away from the pads, the positive track is on the left.
    pub left: bool,
    /// Each track from its pad to its side of `g`, positive first; one point when it is there already.
    pub paths: [Vec<Point>; 2],
    pub len: f64,
    /// Straight out of two ends one behind the other, the further track around the nearer end.
    pub in_line: bool,
}

impl Lead {
    /// Where the pair, half its pitch being `s`, sets off for `to`: at `e`, or before that when it
    /// would run past `to` and have to come back.
    pub fn off(&self, to: Point, s: f64) -> Point {
        let u = unit(self.g, self.e);
        let v = to - self.g;
        let (on, over) = (v.x as f64 * u.0 + v.y as f64 * u.1, v.y as f64 * u.0 - v.x as f64 * u.1);
        let free = on - over.abs();
        if free <= 0.0 || free >= self.g.distance(self.e) { self.e } else { along(self.g, u, free.max(AFTER * s)) }
    }
}

/// Where a pair comes from (or goes to) as it nears two ends that lie in line with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Toward {
    pub at: Point,
    /// The pair stands at `at` already: best it keeps straight on from there.
    pub fixed: bool,
}

impl Toward {
    /// The pair at `at`, when `ends` are in line with it. Of a place that is not `fixed` only the
    /// direction counts, so it is the same for every pointer on that side.
    pub fn of(ends: [Point; 2], at: Point, fixed: bool) -> Option<Toward> {
        let (m, axis) = (mid(ends), unit(ends[0], ends[1]));
        let t = unit(m, at);
        let d = t.0 * axis.0 + t.1 * axis.1;
        (d.abs() > 0.7).then(|| Toward { at: if fixed { at } else { along(m, axis, d.signum() * 1e6) }, fixed })
    }

    fn lies(self, m: Point, u: (f64, f64)) -> bool {
        let t = unit(m, self.at);
        t.0 * u.0 + t.1 * u.1 > 0.7
    }
}

/// How far the pair goes on, in half pitches, from where it comes together to a bend of 45 degrees.
pub(crate) const AFTER: f64 = 0.45;

/// A direction to leave in, and whether it is one of the [`COMPASS`].
type Dir = ((f64, f64), bool);

/// The two ways from `a` to `b` with one 45 degree bend, seen along `u`: straight first, then
/// slanted first.
fn bends(a: Point, b: Point, (u, compass): Dir) -> Vec<Vec<Point>> {
    if compass {
        let mut c = search::corner_paths(a, b, Corner::D45);
        c.reverse();
        return c;
    }
    let v = b - a;
    let (dx, dy) = (v.x as f64 * u.0 + v.y as f64 * u.1, v.y as f64 * u.0 - v.x as f64 * u.1);
    let k = dx.abs().min(dy.abs());
    let (fx, fy) = (k * dx.signum(), k * dy.signum());
    let slant = pt((fx * u.0 - fy * u.1).round() as Coord, (fx * u.1 + fy * u.0).round() as Coord);
    [vec![a, b - slant, b], vec![a, a + slant, b]].into_iter().map(search::dedup).collect()
}

/// A track from `a` to `b`, arriving along `u`: with one bend, straight when that is short, or
/// (`walk`) around what is in the way, and clean as it goes on to `on`. Best it does not turn by more
/// than 45 degrees as it arrives, nor makes a step of less than `small`. Err(true): there is a way around, but it is not clean.
fn track(f: &Field, a: Point, [b, on]: [Point; 2], dir: Dir, walk: bool, small: Coord) -> Result<Vec<Point>, bool> {
    let u = dir.0;
    let turn = |p: &[Point]| {
        let n = p.len();
        let d = unit(p[n - 2], p[n - 1]);
        d.0 * u.0 + d.1 * u.1
    };
    // The shape costs nothing to look at, so that comes first.
    let arrives = |p: &[Point]| turn(p) > SQUARE && clean(&[p, &[on]].concat(), f.width);
    if a == b {
        return Ok(vec![a]);
    }
    let mut ways = bends(a, b, dir);
    ways.sort_by_key(|p| (turn(p) < 0.5, step(&[p, &[on][..]].concat(), small).is_some()));
    // At an angle of its own only as far as it is still at the pad.
    if a.distance(b) <= 2.0 * f.width as f64 {
        ways.push(vec![a, b]);
    }
    if let Some(p) = ways.into_iter().find(|p| arrives(p) && p.windows(2).all(|w| f.clear(w[0], w[1]))) {
        return Ok(p);
    }
    if !walk {
        return Err(false);
    }
    let r = search::walkaround_with(f, a, b, Corner::D45, search::PUSH);
    let far = 4.0 * a.distance(b) + 12.0 * f.width as f64;
    if !r.reached || r.path.len() < 2 || length(&r.path) >= far {
        return Err(false);
    }
    Some(search::gloss(f, &r.path, Corner::D45)).filter(|p| arrives(p)).ok_or(true)
}

/// Both tracks to their sides of `g`: the positive first, and if the other then has no way, the
/// other first. `near`: that one first instead. `more`: that much further from each other than the
/// clearance asks. Err as in [`track`].
fn both(lane: &Lane, ends: [Point; 2], to: [[Point; 2]; 2], dir: Dir, walk: bool, small: Coord, (near, more): (usize, Coord)) -> Result<[Vec<Point>; 2], bool> {
    for first in [near, 1 - near] {
        let second = 1 - first;
        let a = match track(&lane.track(first, lane.walls), ends[first], to[first], dir, walk, small) {
            Ok(a) => a,
            Err(false) => continue,
            bent => return bent.map(|_| Default::default()),
        };
        let mut walls = lane.walls.to_vec();
        walls.extend(lane.wide_wall(first, &a, more));
        match track(&lane.track(second, &walls), ends[second], to[second], dir, walk, small) {
            Err(false) => {}
            b => return b.map(|b| if first == 0 { [a, b] } else { [b, a] }),
        }
    }
    Err(false)
}

/// What the tries in one direction have come to.
#[derive(Default)]
struct Tries {
    walks: usize,
    /// The small step in the last way looked at, also one where the two are too near.
    step: Option<Point>,
}

/// One direction out of two ends, with the positive on one side of it.
struct Side<'a> {
    lane: &'a Lane<'a>,
    /// For the two tracks and their gap as one.
    fat: &'a Field<'a>,
    ends: [Point; 2],
    m: Point,
    dir: Dir,
    left: bool,
    /// From the middle to the positive.
    side: f64,
    /// The ends stand just as the pair does.
    aligned: bool,
    hard: bool,
    in_line: bool,
    near: usize,
    small: Coord,
    /// Where the pair may come together, from `m`.
    range: [f64; 2],
    pace: f64,
}

impl Side<'_> {
    /// The nearest way without a small step, for the pair that far to the side: `shifts`, and with
    /// `more` also where a track then runs straight. True: out of time.
    fn search(&self, mut shifts: Vec<f64>, more: bool, out: &mut Vec<Lead>) -> bool {
        let mut from = vec![0; shifts.len()];
        // A way with a small step in it, used if a little further on there is none without.
        let mut spare: Option<(usize, Lead)> = None;
        // A track goes a long way round to keep its gap: the shortest of both together, from there to
        // a little further on.
        let mut round: Option<(usize, Lead)> = None;
        let (mut k, mut next, mut tries) = (0, 0, Tries::default());
        let mut late = false;
        while k < 24 && spare.as_ref().or(round.as_ref()).is_none_or(|s| k < s.0 + 4) {
            let i = next;
            next += 1;
            if i >= shifts.len() {
                (k, next) = (k + 1, 0);
                continue;
            }
            if k < from[i] {
                continue;
            }
            // Out of time for this move: what was found so far has to do.
            late = self.lane.ix.spent();
            let t = self.range[0] + k as f64 * self.pace;
            if late || t > self.range[1] {
                break;
            }
            // To spare a small step simple ways do: walking costs much.
            let most = match (&spare, &round) {
                (Some(_), _) => 0,
                (_, Some(_)) => 12,
                _ if self.in_line => 8,
                _ => 3,
            };
            let way = self.at(t, shifts[i], most, &mut tries);
            // With the pair that much to the side this track runs straight, and the other takes
            // the step on its pad.
            let aside = tries.step.map(|d| shifts[i] - (d.y as f64 * self.dir.0.0 - d.x as f64 * self.dir.0.1));
            if let Some(aside) = aside.filter(|a| more && shifts.len() < 6 && shifts.iter().all(|s| (s - a).abs() > 100.0)) {
                shifts.push(aside);
                from.push(k);
            }
            let (lead, far) = match way {
                Ok(l) => l,
                Err(bent) => {
                    // A walk costs much, and a little further on it comes back the same way:
                    // twice the spacing gives its last piece a length.
                    if bent {
                        from[i] = k + 4;
                    }
                    continue;
                }
            };
            if far || round.is_some() {
                let long = |l: &Lead| l.paths.iter().map(|p| length(p)).sum::<f64>() - 2.0 * self.m.distance(l.g);
                let first = round.as_ref().map_or(k, |r| r.0);
                if round.as_ref().is_none_or(|r| tries.step.is_none() && long(&lead) < long(&r.1)) {
                    round = Some((first, lead));
                }
                continue;
            }
            if tries.step.is_none() {
                out.push(lead);
                return late;
            }
            spare.get_or_insert((k, lead));
        }
        out.extend(spare.map(|s| s.1).or(round.map(|r| r.1)));
        late
    }

    /// The pair coming together `t` along and `shift` to the side, and whether a track goes a long
    /// way round to keep its gap from the other. Only the first `most` walks are made. Err as in
    /// [`track`].
    fn at(&self, t: f64, shift: f64, most: usize, tries: &mut Tries) -> Result<(Lead, bool), bool> {
        tries.step = None;
        let (lane, ends, side, in_line) = (self.lane, self.ends, self.side, self.in_line);
        let u = self.dir.0;
        let n = (-u.1, u.0);
        let m = along(self.m, n, shift);
        let (g, e) = (along(m, u, t), along(m, u, t + side.abs() + 10_000.0));
        if !self.fat.clear(g, e) {
            return Err(false);
        }
        let to = [along(g, n, side), along(g, n, -side)];
        let on = [along(e, n, side), along(e, n, -side)];
        let whole = |paths: &[Vec<Point>; 2], i: usize| [paths[i].as_slice(), &[on[i]]].concat();
        let apart = |paths: &[Vec<Point>; 2]| lane.apart(&[0, 1].map(|i| of_path(&whole(paths, i), lane.width)));
        let stepped = |paths: &[Vec<Point>; 2]| (0..2).find_map(|i| step(&whole(paths, i), self.small));
        let mut far = false;
        let paths = if self.aligned && t == 0.0 && shift == 0.0 {
            [vec![ends[0]], vec![ends[1]]]
        } else {
            // Beside the nearer end there is no room for the further track to come round it.
            if in_line && !(0..2).all(|i| lane.track(i, lane.walls).clear(to[i], to[i])) {
                return Err(false);
            }
            tries.walks += 1;
            let walk = (self.hard || in_line) && tries.walks <= most;
            let find = |more: Coord| both(lane, ends, [[to[0], on[0]], [to[1], on[1]]], self.dir, walk, self.small, (self.near, more));
            let paths = find(0)?;
            if apart(&paths) {
                paths
            } else {
                tries.step = stepped(&paths);
                // Side by side they have to keep further apart than elsewhere.
                let more = (lane.least - lane.ix.world.clearance(lane.infos[0], lane.infos[1])).max(0);
                // Too near what is laid already: the same way again would be too.
                if more == 0 {
                    return Err(false);
                }
                let wide = find(more)?;
                far = (0..2).any(|i| length(&wide[i]) > length(&paths[i]) + 2.0 * more as f64);
                wide
            }
        };
        if !apart(&paths) || !lane.clear([&whole(&paths, 0), &whole(&paths, 1)], [0, 0]) {
            return Err(false);
        }
        let len = length(&paths[0]).max(length(&paths[1]));
        tries.step = stepped(&paths);
        Ok((Lead { g, e, left: self.left, paths, len, in_line }, far))
    }
}

/// The ways out of `ends` (positive, negative), at most one per direction and side, the pair
/// coming together as near the pads as there is room, but not nearer than `gather`. With `hard` a
/// track may also walk around things on its way, and the two may change sides by passing around
/// each other's pad. With `toward` only the ways straight out of two ends in line with it, the
/// further track around the nearer end. `turned`: the pads stand at an angle off the 45s, and the way
/// square to them is as good as any. `line`: only the ways where the pair then runs straight to there,
/// coming together in front of it instead of half way between the two ends.
pub(crate) fn leads(lane: &Lane, ends: [Point; 2], gather: Coord, hard: bool, toward: Option<Toward>, (turned, line): (bool, Option<Point>)) -> Vec<Lead> {
    let s = half_pitch(lane.width, lane.gap);
    let (v, m) = (ends[1] - ends[0], mid(ends));
    let h = v.length() / 2.0;
    if h < 1.0 {
        return vec![];
    }
    // Told where to come together, the tracks keep apart until there.
    let small = if gather > 0 { 0 } else { lane.width };
    let mut dirs: Vec<Dir> = COMPASS.iter().map(|&(x, y)| (unit(Point::default(), pt(x * 1_000_000, y * 1_000_000)), true)).collect();
    let axis = unit(ends[0], ends[1]);
    if !dirs.iter().any(|(d, _)| (d.0 * axis.0 + d.1 * axis.1).abs() < 1e-3) {
        dirs.extend([((-axis.1, axis.0), false), ((axis.1, -axis.0), false)]);
    }
    let none = |o: &Ob| (lane.skip)(o) || o.net.is_some_and(|n| lane.nets.contains(&n));
    let fat = Field::new(lane.ix, lane.layer, 2 * lane.width + lane.gap, lane.infos[0], Some(lane.nets[0]), &none, lane.walls);
    let pace = (s / 2.0).max(50_000.0);
    let mut out = vec![];
    for (u, compass) in dirs {
        // Square to two ends that only happen to lie like that when no other way has room.
        if !compass && !turned && (line.is_some() || !out.is_empty()) {
            break;
        }
        // How much of the spacing lies across the direction; the sign says which side is which.
        let across = u.0 * axis.1 - u.1 * axis.0;
        for left in [across < 0.0, across >= 0.0] {
            let natural = left == (across < 0.0) && across.abs() > 0.35;
            let in_line = toward.is_some();
            if !toward.map_or(natural || hard, |t| across.abs() <= 0.35 && t.lies(m, u)) {
                continue;
            }
            let aligned = natural && (h - s).abs() < 1000.0 && across.abs() > 0.999;
            let nearest = if aligned { 0.0 } else { (h * across.abs() - s).abs() + h * (1.0 - across * across).max(0.0).sqrt() };
            let side = if left { s } else { -s };
            let n = (-u.1, u.0);
            // Half way between the two, else straight on from one of them, past the other.
            let off = |end: Point, side: f64| (end.x - m.x) as f64 * n.0 + (end.y - m.y) as f64 * n.1 - side;
            let near = usize::from(in_line && (v.x as f64 * u.0 + v.y as f64 * u.1) > 0.0);
            // No bend but the ones at the pads, where the pair stands in front of them.
            let on_line = toward.filter(|t| t.fixed).map(|t| t.at).or(line).map(|p| off(p, 0.0)).filter(|o| o.abs() <= if in_line { h } else { 2.0 * h });
            let ahead = |p: Point| (p.x - m.x) as f64 * u.0 + (p.y - m.y) as f64 * u.1;
            // As far as the track that has to move over most needs for that, and before the pointer.
            let (nearest, last) = match line.zip(on_line) {
                Some((p, o)) => ((0..2).map(|i| ahead(ends[i]) + (off(ends[i], if i == 0 { side } else { -side }) - o).abs()).fold(0.0, f64::max), ahead(p) - AFTER * s),
                None if line.is_some() => continue,
                None => (nearest, f64::MAX),
            };
            let shifts = if let Some(on) = on_line {
                vec![on]
            } else if hard || in_line { vec![0.0, off(ends[0], side), off(ends[1], -side)] } else { vec![0.0] };
            let range = [nearest.max(gather as f64), last];
            let way = Side { lane, fat: &fat, ends, m, dir: (u, compass), left, side, aligned, hard, in_line, near, small, range, pace };
            if way.search(shifts, on_line.is_none(), &mut out) {
                return out;
            }
        }
    }
    out
}
