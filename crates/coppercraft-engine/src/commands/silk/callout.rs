//! Callouts: the texts of one part, or of a tight group of parts, set in free space with a line to
//! the part. A group's texts stand in a box, laid out as its parts are.
//!
//! The lines are silkscreen in the footprint of the part they lead to, so they move with it. That
//! part remembers them in a hidden parameter, and they are known by their shape without it.

use super::space::{self, Hull, Space, overlay};
use super::{Label, turned};
use coppercraft_model::geom::{Coord, Point, Rect, mm, pt};
use coppercraft_model::pcb::{Board, Component, Item, Kind, Layer, Text};
use coppercraft_model::{Id, Param};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const CALLOUTS: &str = "_SilkCallouts";
/// How far the line starts from a text with no box.
const START: Coord = 200_000;
/// How far from the part it ends.
const END: Coord = 290_000;
/// Rows and columns of a box are this far apart.
const COLUMN: Coord = 400_000;
/// Parts closer than this can share a box.
const NEAR: Coord = 1_200_000;
/// So many share one, and more where the ones in the middle cannot be reached otherwise.
pub(super) const MOST: [usize; 3] = [9, 18, 36];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(in super::super) struct Callout {
    /// The lines in this part's footprint: the box, when there is one, then the leader from the
    /// text to the part.
    pub(super) lines: Vec<Id>,
    /// Each text: its part, and whether it is the comment.
    pub(super) texts: Vec<(Id, bool)>,
}

pub(super) fn of(c: &Component) -> Vec<Callout> {
    coppercraft_model::param(&c.params, CALLOUTS).and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default()
}

pub(in super::super) fn set(c: &mut Component, callouts: &[Callout]) {
    c.params.retain(|p| p.name != CALLOUTS);
    if !callouts.is_empty() {
        c.params.push(Param { name: CALLOUTS.into(), value: serde_json::to_string(callouts).unwrap_or_default() });
    }
}

/// The lines of a part's callouts, for its footprint to keep when it is loaded again.
pub(in super::super) fn lines(c: &Component) -> impl Iterator<Item = &Item> {
    let ids: Vec<Id> = of(c).into_iter().flat_map(|k| k.lines).collect();
    c.footprint.items.iter().filter(move |i| ids.contains(&i.id))
}

/// Take a part's callouts off it, as from a copy, whose text stands beside other parts.
pub(in super::super) fn strip(c: &mut Component) {
    let ids: Vec<Id> = lines(c).map(|i| i.id).collect();
    c.footprint.items.retain(|i| !ids.contains(&i.id));
    set(c, &[]);
}

/// A part's lines of a callout on the board, or none when some are gone.
pub(super) fn drawn(c: &Component, k: &Callout) -> Option<Vec<(Point, Point, Coord)>> {
    let pl = c.placement.xf();
    let line = |id: &Id| match &c.footprint.items.iter().find(|i| i.id == *id)?.kind {
        Kind::Track { a, b, width, .. } => Some((pl.apply(*a), pl.apply(*b), width / 2)),
        _ => None,
    };
    k.lines.iter().map(line).collect()
}

/// Whether a callout still does its work: each text in its box, or at the start of its line, on
/// the part's side, clear, and the line still ending at the part.
pub(super) fn holds(space: &Space, side: usize, owner: usize, lines: &[(Point, Point, Coord)], texts: &[&Label]) -> bool {
    let Some(((first, last), body)) = lines.first().zip(lines.last()).zip(space.bodies[owner]) else { return false };
    let boxed = lines.len() > 4;
    let frame: Rect = lines.iter().take(4).flat_map(|(a, b, _)| [*a, *b]).collect();
    let near = |t: &&Label| if boxed { frame.contains(t.hull.bbox.min) && frame.contains(t.hull.bbox.max) } else { t.hull.distance(&Hull::of(&[first.0])) <= (START + 100_000) as f64 };
    texts.iter().all(|t| t.side == side && space.clear(side, &t.hull, t.part, false))
        && if boxed { texts.iter().all(near) } else { texts.iter().any(near) }
        && body.distance(&Hull::of(&[last.1])) <= (2 * END) as f64
        && lines.iter().all(|(a, b, half)| space.clear_line(side, &Hull::of(&[*a, *b]), *half, owner))
}

/// The callouts of a part that does not remember them, as after a trip through Altium's files, by
/// how [`find`] draws them: a box with texts in it, or one of the part's own texts, and a line from
/// there to exactly where a line ends beside the part.
pub(super) fn recognised(b: &Board, part: usize, labels: &[Label]) -> Vec<Callout> {
    let (c, side) = (&b.components[part], usize::from(b.components[part].placement.mirror));
    let pl = c.placement.xf();
    let tracks: Vec<(Id, Point, Point)> = c.footprint.items.iter().filter_map(|i| if let Kind::Track { layer, a, b, .. } = &i.kind { overlay(*layer).then(|| (i.id, pl.apply(*a), pl.apply(*b))) } else { None }).collect();
    // Other programs round to their own units.
    let same = |a: Point, b: Point| a.distance(b) < 2_000.0;
    let mut out = vec![];
    let mut at = 0;
    while at < tracks.len() {
        let rest = &tracks[at..];
        at += 1;
        let boxed = rest.len() > 4 && (0..4).all(|i| same(rest[i].2, rest[(i + 1) % 4].1));
        let first = if boxed { 4 } else { 0 };
        let start = rest[first].1;
        let frame: Rect = rest[..4.min(rest.len())].iter().map(|t| t.1).collect();
        let on_edge = |r: Rect| same(start, pt(start.x.clamp(r.min.x, r.max.x), start.y.clamp(r.min.y, r.max.y))) && !r.inflate(-2_000).contains(start);
        let on_side = labels.iter().filter(|l| l.side == side);
        let texts: Vec<&Label> = if boxed {
            on_side.filter(|l| on_edge(frame) && frame.contains(l.hull.bbox.min) && frame.contains(l.hull.bbox.max)).collect()
        } else {
            let own: Vec<&Label> = on_side.filter(|l| l.part == part).collect();
            let from = |t: &[&Label]| !t.is_empty() && on_edge(t.iter().fold(Rect::EMPTY, |r, l| r.union(l.hull.bbox)).inflate(START));
            if from(&own) { own } else { own.into_iter().filter(|l| from(&[l])).collect() }
        };
        if texts.is_empty() {
            continue;
        }
        let ended = (first + 1..=(first + 2).min(rest.len())).find(|&n| {
            let ids: Vec<Id> = rest[..n].iter().map(|t| t.0).collect();
            (first + 1..n).all(|i| same(rest[i - 1].2, rest[i].1)) && space::body_hull(c, |i| ids.contains(&i.id)).is_some_and(|h| ends(h.bbox).iter().any(|e| same(*e, rest[n - 1].2)))
        });
        if let Some(n) = ended {
            out.push(Callout { lines: rest[..n].iter().map(|t| t.0).collect(), texts: texts.iter().map(|l| (b.components[l.part].id, l.comment)).collect() });
            at += n - 1;
        }
    }
    out
}

/// Where a line can end beside a part with that body: at the middles of its sides and its corners.
fn ends(body: Rect) -> [Point; 8] {
    let (r, c) = (body.inflate(END), body.centre());
    [pt(c.x, r.max.y), pt(c.x, r.min.y), pt(r.min.x, c.y), pt(r.max.x, c.y), r.min, r.max, pt(r.min.x, r.max.y), pt(r.max.x, r.min.y)]
}

/// A callout that found its place.
pub(super) struct Found {
    /// The part the line leads to.
    pub(super) owner: usize,
    pub(super) lines: Vec<(Point, Point)>,
    /// Each text by number, as it is now.
    pub(super) texts: Vec<(usize, Text, Hull)>,
    pub(super) bbox: Rect,
}

impl Found {
    /// The lines as items of the owner's footprint.
    pub(super) fn items(&self, c: &Component, half: Coord, mut id: impl FnMut() -> Id) -> Vec<Item> {
        // A part on the bottom shows its top overlay there, so the lines are on that either way.
        let (pl, layer) = (c.placement.xf(), Layer::TopOverlay);
        self.lines.iter().map(|(a, b)| Item { id: id(), origin: None, net: None, kind: Kind::Track { layer, a: pl.unapply(*a), b: pl.unapply(*b), width: 2 * half } }).collect()
    }
}

/// Add the nearest parts of `pool` to a group until it has `most`, none further off than the
/// parts of a box may be. They leave the pool.
pub(super) fn grow(space: &Space, group: &mut Vec<usize>, pool: &mut Vec<usize>, most: usize) {
    let apart = |p: usize, q: usize| space.bodies[p].zip(space.bodies[q]).map_or(f64::INFINITY, |(p, q)| p.distance(&q));
    let mut far: Vec<f64> = pool.iter().map(|&p| group.iter().map(|&q| apart(p, q)).fold(f64::INFINITY, f64::min)).collect();
    while group.len() < most {
        let Some((i, _)) = far.iter().enumerate().filter(|(_, d)| **d <= NEAR as f64).min_by(|a, b| a.1.total_cmp(b.1)) else { break };
        far.remove(i);
        let next = pool.remove(i);
        far.iter_mut().zip(pool.iter()).for_each(|(d, &p)| *d = d.min(apart(p, next)));
        group.push(next);
    }
}

/// Which row (or column) each value is in, when values closer than `within` share one.
pub(super) fn bands(values: &[Coord], within: Coord) -> Vec<usize> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by_key(|&i| values[i]);
    let (mut out, mut band, mut start) = (vec![0; values.len()], 0, None);
    for i in order {
        let from = *start.get_or_insert(values[i]);
        if values[i] - from > within {
            band += 1;
            start = Some(values[i]);
        }
        out[i] = band;
    }
    out
}

/// The texts in `mine` of `parts` laid out as the parts are, from (0, 0) up, and the size of it all.
fn layout(space: &Space, parts: &[usize], mine: &[usize], labels: &[Label], comp: impl Fn(usize) -> Component, floor: Option<Coord>, half: Coord) -> Option<(Vec<(usize, Text, Hull)>, Rect)> {
    let bodies: Vec<Rect> = parts.iter().filter_map(|&p| space.bodies[p].map(|h| h.bbox)).collect();
    // Parts in line share a row or column; no two may share both, so with parts on top of one
    // another the lines are drawn finer.
    let least = |size: fn(&Rect) -> Coord| bodies.iter().map(size).min().unwrap_or(0) / 2;
    let cells = |part: Coord| {
        let columns = bands(&bodies.iter().map(|b| b.centre().x).collect::<Vec<_>>(), least(Rect::width) / part);
        (columns, bands(&bodies.iter().map(|b| b.centre().y).collect::<Vec<_>>(), least(Rect::height) / part))
    };
    let own = |(columns, rows): &(Vec<usize>, Vec<usize>)| columns.iter().zip(rows).collect::<HashSet<_>>().len() == parts.len();
    let (columns, rows) = [1, 2, 4, 1000].into_iter().map(cells).find(own)?;
    let gap = space.silk_gap;
    // Each part's texts, the designator on top: (texts, width, height).
    let mut cells = vec![];
    for &p in parts {
        let c = comp(p);
        let mut own: Vec<usize> = mine.iter().copied().filter(|&n| labels[n].part == p).collect();
        own.sort_by_key(|&n| std::cmp::Reverse(labels[n].comment));
        let (mut texts, mut size) = (vec![], pt(0, 0));
        for n in own {
            let t = &labels[n].text;
            let (t, hull) = turned(&c, t, 0.0, floor.map_or(t.height, |f| f.min(t.height)), half)?;
            let y = if size.y > 0 { size.y + gap } else { 0 };
            size = pt(size.x.max(hull.bbox.width()), y + hull.bbox.height());
            texts.push((n, t, hull, y));
        }
        cells.push((texts, size));
    }
    // Where each column and row starts, from the widest and tallest in it.
    let starts = |of: &[usize], size: &dyn Fn(usize) -> Coord, between: Coord| {
        let mut at = vec![0; of.iter().max().map_or(0, |m| m + 1) + 1];
        for band in 0..at.len() - 1 {
            at[band + 1] = at[band] + between + (0..of.len()).filter(|&i| of[i] == band).map(size).max().unwrap_or(0);
        }
        at
    };
    let (xs, ys) = (starts(&columns, &|i| cells[i].1.x, COLUMN), starts(&rows, &|i| cells[i].1.y, gap));
    let mut out = vec![];
    for (i, (texts, _)) in cells.iter().enumerate() {
        let (left, right, bottom) = (xs[columns[i]], xs[columns[i] + 1] - COLUMN, ys[rows[i]]);
        for (n, t, hull, y) in texts {
            let to = pt((left + right - hull.bbox.width()) / 2, bottom + y);
            out.push((*n, t.clone(), hull.moved(to - hull.bbox.min)));
        }
    }
    let all = out.iter().fold(Rect::EMPTY, |r, (_, _, h)| r.union(h.bbox));
    Some((out, all))
}

/// The ways from the box `from` to `to`: straight along an axis or a diagonal, else with one bend.
fn ways(from: Rect, to: Point) -> Vec<Vec<Point>> {
    let a = pt(to.x.clamp(from.min.x, from.max.x), to.y.clamp(from.min.y, from.max.y));
    let d = to - a;
    if d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs() {
        return vec![vec![a, to]];
    }
    let short = d.x.abs().min(d.y.abs());
    let slant = pt(short * d.x.signum(), short * d.y.signum());
    vec![vec![a, a + slant, to], vec![a, to - slant, to]]
}

/// Places for a box of `size` round `about`, nearest first, level with it before off to a side.
fn spots(about: Rect, size: Point, out: Coord) -> impl Iterator<Item = Rect> {
    let (c, step) = (about.centre(), mm(1.0));
    let (above, below, right, left) = (about.max.y + out, about.min.y - out - size.y, about.max.x + out, about.min.x - out - size.x);
    let most = (about.width().max(about.height()) + size.x.max(size.y)) / 2 + out;
    (0..=most / step).flat_map(move |n| [n * step, -n * step].into_iter().take(if n == 0 { 1 } else { 2 })).flat_map(move |d| {
        let (x, y) = (c.x - size.x / 2 + d, c.y - size.y / 2 + d);
        let along = |a: Coord, lo: Coord, hi: Coord, s: Coord| a + s >= lo - out && a <= hi + out;
        let (level, upright) = (along(x, about.min.x, about.max.x, size.x), along(y, about.min.y, about.max.y, size.y));
        [level.then(|| pt(x, above)), upright.then(|| pt(right, y)), level.then(|| pt(x, below)), upright.then(|| pt(left, y))]
    }).flatten().map(move |p| Rect { min: p, max: p + size })
}

/// The searches that found nothing: where their lines could end, and for how many texts.
pub(super) type Failed = Vec<(HashSet<Point>, usize)>;

/// Find a place for the texts in `mine` of `parts` and a line to one of them. No use looking where
/// one for no more texts, with every end this one has, was in `failed`. Text goes down to `floor`
/// high, and lines are drawn with half width `half`.
pub(super) fn find(space: &Space, parts: &[usize], mine: &[usize], labels: &[Label], comp: impl Fn(usize) -> Component, (floor, half): (Coord, Coord), failed: &mut Failed) -> Option<Found> {
    let side = labels.iter().find(|l| l.part == parts[0])?.side;
    let bodies: Vec<(usize, Rect)> = parts.iter().filter_map(|&p| space.bodies[p].map(|h| (p, h.bbox))).collect();
    let about = bodies.iter().fold(Rect::EMPTY, |r, b| r.union(b.1));
    let boxed = parts.len() > 1;
    let ends: Vec<(usize, Point)> = bodies.iter().flat_map(|&(p, b)| ends(b).map(|e| (p, e))).filter(|(p, e)| space.clear_line(side, &Hull::of(&[*e]), half, *p)).collect();
    if ends.is_empty() || failed.iter().any(|(e, n)| *n <= mine.len() && ends.iter().all(|x| e.contains(&x.1))) {
        return None;
    }
    let sizes = [None, Some(floor)].map(|f| layout(space, parts, mine, labels, &comp, f, half));
    for (roomy, reach) in [(true, mm(12.0)), (false, mm(25.0))] {
        for (texts, all) in sizes.iter().flatten() {
            // The text and the box round it, and where its line runs.
            let pad = if boxed { space.silk_gap + half } else { START };
            let edge = all.inflate(pad);
            let outer = if boxed { edge.inflate(half) } else { *all };
            for step in 1..=reach / mm(0.5) {
                for spot in spots(about, pt(outer.width(), outer.height()), step * mm(0.5)) {
                    if !space.clear(side, &Hull::rect(spot), super::space::FREE, roomy) {
                        continue;
                    }
                    let d = spot.min - outer.min;
                    let edge = Rect { min: edge.min + d, max: edge.max + d };
                    let mut near: Vec<_> = ends.iter().map(|(p, e)| (pt(e.x.clamp(edge.min.x, edge.max.x), e.y.clamp(edge.min.y, edge.max.y)).distance(*e), *p, *e)).filter(|x| x.0 > 0.0).collect();
                    near.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let line = near.iter().take(6).find_map(|&(_, p, e)| {
                        let free = |w: &Vec<Point>| w.windows(2).all(|s| space.clear_line(side, &Hull::of(s), half, p));
                        ways(edge, e).into_iter().find(free).map(|w| (p, w))
                    });
                    let Some((owner, way)) = line else { continue };
                    let c = super::space::corners(edge);
                    let frame = (0..if boxed { 4 } else { 0 }).map(|i| (c[i], c[(i + 1) % 4]));
                    let lines = frame.chain(way.windows(2).map(|s| (s[0], s[1]))).collect();
                    let texts = texts.iter().map(|(n, t, h)| (*n, t.clone(), h.moved(d))).collect();
                    return Some(Found { owner, lines, texts, bbox: spot });
                }
            }
        }
    }
    failed.push((ends.into_iter().map(|e| e.1).collect(), mine.len()));
    None
}
