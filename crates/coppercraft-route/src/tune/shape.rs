//! How tuning bumps are drawn: their corners, and the tracks and arcs a bump is made of.

use super::{Style, TuneOptions};
use coppercraft_geom::{Arc, Coord, Point, pt};
use coppercraft_model::tuning::TuningCorners;
use serde::Serialize;

/// How far the chords an arc is checked as may be inside it.
pub(super) const CHORD: Coord = 100;

/// The corners of a tuning pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Corners {
    /// Arcs, as large as the bumps allow.
    #[default]
    Rounded,
    /// 45 degree lines.
    Lines,
    /// Not cut at all.
    Square,
}

impl Corners {
    pub const ALL: [Corners; 3] = [Corners::Rounded, Corners::Lines, Corners::Square];

    /// By our name or by Altium's ("mitered arcs", "mitered lines").
    pub fn parse(s: &str) -> Option<Corners> {
        match s.trim().to_ascii_lowercase().replace(['_', '-'], " ").as_str() {
            "rounded" | "round" | "arcs" | "mitered arcs" => Some(Corners::Rounded),
            "45" | "45 degree" | "45 degrees" | "lines" | "mitered lines" => Some(Corners::Lines),
            "square" => Some(Corners::Square),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Corners::Rounded => "rounded",
            Corners::Lines => "45",
            Corners::Square => "square",
        }
    }

    /// The ways to draw these corners, best first: smaller ones where there is too little room,
    /// then 45 degrees. Never square unless asked.
    pub(super) fn ways(self) -> Vec<Bend> {
        let bends = |corners, fit: &[f64]| fit.iter().map(|&fit| Bend { corners, fit }).collect::<Vec<_>>();
        match self {
            Corners::Rounded => [bends(self, &[1.0, 0.7, 0.45, 0.0]), bends(Corners::Lines, &[1.0, 0.0])].concat(),
            Corners::Lines => bends(self, &[1.0, 0.5, 0.0]),
            Corners::Square => bends(self, &[0.0]),
        }
    }
}

/// A corner style and its size: 1 the largest the bumps allow, 0 the smallest that is still smooth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Bend {
    pub corners: Corners,
    pub fit: f64,
}

/// The ways to draw a pattern's corners, best first: those asked for, then smaller ones.
pub(super) fn corner_ways(corners: TuningCorners, miter: f64) -> Vec<Bend> {
    let (kind, fit) = match corners {
        TuningCorners::Square => (Corners::Square, 0.0),
        TuningCorners::Rounded => (Corners::Rounded, 1.0),
        _ if miter <= 0.0 => (Corners::Square, 0.0),
        TuningCorners::MiteredArcs => (Corners::Rounded, miter / TuningCorners::MOST),
        // At most half of a regular octagon, which is as much as the bumps are ever cut.
        TuningCorners::MiteredLines => (Corners::Lines, (miter / 29.3).min(1.0)),
    };
    let smaller = kind.ways().into_iter().filter(|b| b.corners != kind || b.fit < fit);
    std::iter::once(Bend { corners: kind, fit }).chain(smaller).collect()
}

/// One track or arc of a tuned path.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Piece {
    Line(Point, Point),
    Arc(Arc),
}

/// The tracks and arcs in place of a straight track, end to end from its `a` to its `b`.
pub type Path = Vec<Piece>;

impl Piece {
    pub fn start(&self) -> Point {
        match self {
            Piece::Line(a, _) => *a,
            Piece::Arc(a) => a.start_point(),
        }
    }

    pub fn end(&self) -> Point {
        match self {
            Piece::Line(_, b) => *b,
            Piece::Arc(a) => a.end_point(),
        }
    }

    pub(super) fn length(&self) -> f64 {
        match self {
            Piece::Line(a, b) => a.distance(*b),
            Piece::Arc(a) => a.radius as f64 * a.sweep.abs().to_radians(),
        }
    }

    /// Straight lines along it, within `err` of an arc.
    pub fn chords(&self, err: Coord) -> Vec<Point> {
        match self {
            Piece::Line(a, b) => vec![*a, *b],
            Piece::Arc(a) => a.flatten(err),
        }
    }

    pub(super) fn reversed(self) -> Piece {
        match self {
            Piece::Line(a, b) => Piece::Line(b, a),
            Piece::Arc(a) => Piece::Arc(Arc { start: tidy(a.end_angle()), sweep: -a.sweep, ..a }),
        }
    }
}

pub(super) fn length(path: &[Piece]) -> f64 {
    path.iter().map(Piece::length).sum()
}

/// An angle from 0 to 360 without the last digits of the trigonometry it came from.
fn tidy(deg: f64) -> f64 {
    ((deg * 1e6).round() / 1e6).rem_euclid(360.0)
}

pub(super) type P = (f64, f64);

fn unit(a: P, b: P) -> P {
    let l = (b.0 - a.0).hypot(b.1 - a.1).max(1e-9);
    ((b.0 - a.0) / l, (b.1 - a.1) / l)
}

/// `p` moved `t` along `d`.
fn step(p: P, d: P, t: f64) -> P {
    (p.0 + d.0 * t, p.1 + d.1 * t)
}

/// A track's own frame: along it from `o`, and to its left.
pub(super) struct Frame {
    pub o: Point,
    pub d: P,
}

impl Frame {
    pub fn new(a: Point, b: Point) -> Frame {
        Frame { o: a, d: unit((a.x as f64, a.y as f64), (b.x as f64, b.y as f64)) }
    }

    pub fn local(&self, p: Point) -> P {
        let (x, y) = ((p.x - self.o.x) as f64, (p.y - self.o.y) as f64);
        (x * self.d.0 + y * self.d.1, y * self.d.0 - x * self.d.1)
    }

    pub fn world(&self, (x, y): P) -> Point {
        pt(self.o.x + (self.d.0 * x - self.d.1 * y).round() as Coord, self.o.y + (self.d.1 * x + self.d.0 * y).round() as Coord)
    }
}

/// A line or an arc in a track's frame; angles in radians.
#[derive(Clone, Copy)]
enum Stroke {
    Line(P, P),
    Arc { c: P, r: f64, start: f64, sweep: f64 },
}

impl Stroke {
    fn length(&self) -> f64 {
        match self {
            Stroke::Line(a, b) => (b.0 - a.0).hypot(b.1 - a.1),
            Stroke::Arc { r, sweep, .. } => r * sweep.abs(),
        }
    }
}

/// `k` bumps of height `h` over a length of `run`, drawn one way.
#[derive(Clone, Copy)]
pub(super) struct Bumps<'a> {
    pub bend: Bend,
    pub k: usize,
    pub h: f64,
    pub run: f64,
    /// The most each bump can stand out where there is not room for all of them alike; one of 0
    /// is left out.
    pub caps: &'a [f64],
    /// The line a trombone folds along where it bends: its corners, each with how far along it
    /// is, measured from where the bumps start. Empty where it is straight.
    pub route: &'a [(f64, P)],
}

impl Bumps<'_> {
    /// Bumps of one height.
    pub fn even(bend: Bend, k: usize, h: f64, run: f64) -> Bumps<'static> {
        Bumps { bend, k, h, run, caps: &[], route: &[] }
    }

    fn height(&self, i: usize) -> f64 {
        self.caps.get(i).map_or(self.h, |c| c.min(self.h))
    }
}

/// Where a path of bumps goes: on the lane `off` to the left of the pattern's middle, which is
/// `middle` to the left of the frame's track, from `x0` along it to `side`.
pub(super) struct Place<'a> {
    pub frame: &'a Frame,
    pub x0: f64,
    pub side: f64,
    pub middle: f64,
    pub off: f64,
    /// The ends of the track the path replaces.
    pub ends: (Point, Point),
}

/// The measures a pattern's bumps share.
#[derive(Clone, Copy)]
pub(super) struct Pattern {
    pub style: Style,
    /// Leg to leg, centre to centre.
    pub u: f64,
    /// The most a bump stands out.
    pub amp: f64,
    pub w: f64,
    /// Centre to centre of a pair; 0 for a single track.
    pub d: f64,
    /// Bumps go to both sides in turn.
    pub both: bool,
    /// The smallest radius an arc may have on the inner track.
    pub least: f64,
}

impl Pattern {
    pub fn new(opts: &TuneOptions, w: f64, d: f64) -> Pattern {
        let u = (opts.spacing.map_or(3.0 * w, |g| g as f64) + w + d).round();
        Pattern { style: opts.style, u, amp: opts.amplitude.map_or(opts.style.default_amplitude(w), |a| a as f64), w, d, both: false, least: 0.75 * w }
    }

    /// The corner radius for a bump `h` high, or how far 45 degrees cuts back each side. An
    /// arc is never under three quarters of a track width, on the inner track of a pair either
    /// (tighter than that, 45 degrees is as smooth), but where old copper had tighter ones.
    fn size(&self, bend: Bend, h: f64) -> f64 {
        let saw = self.style == Style::Sawtooth;
        let half = if saw { f64::MAX } else { h / 2.0 };
        match bend.corners {
            Corners::Square => 0.0,
            Corners::Rounded => {
                let most = self.u / if saw { 4.0 } else { 2.0 };
                (most.min(half) * bend.fit).max(self.least + self.d / 2.0).min(self.u / 2.0).round()
            }
            // At its largest the top of a bump is half of a regular octagon.
            Corners::Lines => (0.293 * self.u * bend.fit).max(self.w / 2.0 + 0.3 * self.d).min(0.293 * self.u).min(half),
        }
    }

    /// The middle of the bumps with sharp corners, from (0, 0) to (run, 0). A bump too low for
    /// two quarter arcs of radius `r` in each leg gets sloping legs instead.
    fn outline(&self, b: Bumps, r: f64) -> Vec<P> {
        let u = self.u;
        // A leg at `x` from one height to the other.
        let leg = |x: f64, from: f64, to: f64| {
            let h = (to - from).abs();
            let lean = if b.bend.corners == Corners::Rounded && h < 2.0 * r {
                let cos = 1.0 - h / (2.0 * r);
                r * (cos.acos() / 2.0).tan() * cos
            } else {
                0.0
            };
            [(x - lean, from), (x + lean, to)]
        };
        let bump = |x: f64, y: f64, h: f64| if h > 0.0 { [leg(x, 0.0, h), leg(y, h, 0.0)].concat() } else { vec![] };
        match self.style {
            Style::Accordion if self.both => {
                let height = |i: usize| if i == 0 || i > b.k { 0.0 } else if i % 2 == 1 { b.height(i - 1) } else { -b.height(i - 1) };
                (0..=b.k).filter(|&i| height(i) != height(i + 1)).flat_map(|i| leg(i as f64 * u, height(i), height(i + 1))).collect()
            }
            Style::Accordion => (0..b.k).flat_map(|i| bump(2.0 * i as f64 * u, (2 * i + 1) as f64 * u, b.height(i))).collect(),
            Style::Trombone => self.fold_outline(b.k, b.h, b.run),
            Style::Sawtooth => {
                let alternate = self.both;
                std::iter::once((0.0, 0.0)).chain((0..b.k).filter(|&i| b.height(i) > 0.0).flat_map(move |i| {
                    let h = if alternate && i % 2 == 1 { -b.height(i) } else { b.height(i) };
                    [(2.0 * i as f64 * u, 0.0), ((2 * i + 1) as f64 * u, h), ((2 * i + 2) as f64 * u, 0.0)]
                })).collect()
            }
        }
    }

    /// How far the first run of a trombone of `m` pairs of runs and one more stands out: half
    /// its width when it is centred on the track, else all of it.
    pub fn top(&self, m: usize) -> f64 {
        (if self.both { m } else { 2 * m }) as f64 * self.u
    }

    /// A trombone of `2m + 1` runs `run` long.
    pub fn folded(&self, bend: Bend, m: usize, run: f64) -> Bumps<'static> {
        Bumps::even(bend, 2 * m + 1, self.top(m), run)
    }

    /// The folded run from (0, 0) to (run, 0) with sharp corners: out to `top`, then `n` runs a
    /// pitch apart, turning a pitch in from the two ends so the steps out and back have room.
    fn fold_outline(&self, n: usize, top: f64, run: f64) -> Vec<P> {
        let u = self.u;
        let mut c = vec![(0.0, 0.0), (0.0, top)];
        for i in 0..n {
            let y = top - i as f64 * u;
            if i + 1 == n {
                // The last run is on the track's own line when all is on one side.
                if y.abs() >= 1.0 {
                    c.extend([(run, y), (run, 0.0)]);
                }
            } else {
                let x = if i % 2 == 0 { run - u } else { u };
                c.extend([(x, y), (x, y - u)]);
            }
        }
        c
    }

    /// The bumps with their corners cut, `off` to the left of their middle, with a pitch of
    /// straight track before and after. `None` where the inner track of a pair has no room.
    fn draw(&self, b: Bumps, side: f64, off: f64) -> Option<Vec<Stroke>> {
        // Straight cuts take no more than half of the lowest leg.
        let low = if b.bend.corners == Corners::Lines { (0..b.k).map(|i| b.height(i)).filter(|h| *h > 0.0).fold(b.h, f64::min) } else { b.h };
        let size = self.size(b.bend, low);
        let mut c = vec![(-self.u, 0.0)];
        c.extend(self.outline(b, size).into_iter().map(|(x, y)| (x, side * y)));
        c.push((b.run + self.u, 0.0));
        c.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1.0);
        if !b.route.is_empty() {
            c = follow(&c, b.route, self.u / 2.0)?;
        }
        if b.bend.corners == Corners::Rounded { round(&c, size, off) } else { sharp(&cut(&c, size, self.style != Style::Sawtooth), off) }
    }

    /// The length the bumps add: to the longer track of a pair, as square teeth give its two
    /// tracks different lengths.
    pub fn gain(&self, b: Bumps) -> f64 {
        let one = |b: Bumps, off| self.draw(b, 1.0, off).map_or(0.0, |v| v.iter().map(Stroke::length).sum::<f64>() - b.run - 2.0 * self.u);
        // In a long row of equal bumps each two add what the two before them did.
        let first = 4 + b.k % 2;
        let long = b.caps.is_empty() && b.k > first && self.style != Style::Trombone;
        let added = |off| if long {
            let [x, y] = [first - 2, first].map(|k| one(Bumps { k, run: self.run(k, b.run), ..b }, off));
            y + ((b.k - first) / 2) as f64 * (y - x)
        } else {
            one(b, off)
        };
        let up = added(self.d / 2.0);
        if self.d > 0.0 { up.max(added(-self.d / 2.0)) } else { up }
    }

    /// How much track `k` bumps take of `span`.
    pub fn run(&self, k: usize, span: f64) -> f64 {
        if self.both && self.style == Style::Accordion { k as f64 * self.u } else { self.style.run(k, self.u, span) }
    }

    /// How many bumps fit in `span`.
    pub fn fit(&self, span: f64) -> usize {
        if span < self.u {
            0
        } else if self.both && self.style == Style::Accordion {
            (span / self.u).floor() as usize
        } else {
            self.style.fit(span, self.u)
        }
    }

    pub fn step(&self) -> f64 {
        if self.both && self.style == Style::Accordion { self.u } else { 2.0 * self.u }
    }

    /// How far before its first leg a pattern leaves the straight track.
    pub fn inset(&self, bend: Bend, h: f64) -> f64 {
        self.size(bend, h) + if bend.corners == Corners::Rounded { 0.0 } else { self.d / 2.0 }
    }

    /// How many bumps of full height add `need`, up to `most`.
    pub fn count(&self, bend: Bend, need: f64, run: f64, most: usize) -> Option<usize> {
        (1..=most).find(|&k| self.gain(Bumps::even(bend, k, self.amp, self.run(k, run))) >= need)
    }

    /// Whether two bumps `b` look better than one twice as high: they still turn a full quarter.
    pub fn pairs_up(&self, b: Bumps) -> bool {
        b.bend.corners != Corners::Square && self.style != Style::Trombone && b.h >= 2.0 * self.w + self.d
    }

    /// The path of one track with the bumps in it.
    pub fn path(&self, b: Bumps, at: &Place) -> Option<Path> {
        let strokes = self.draw(b, at.side, at.off)?;
        let frame = at.frame;
        let shift = |p: P| frame.world((p.0 + at.x0, p.1 + at.middle));
        let turn = frame.d.1.atan2(frame.d.0);
        let mut out: Path = strokes
            .into_iter()
            .map(|s| match s {
                Stroke::Line(a, b) => Piece::Line(shift(a), shift(b)),
                Stroke::Arc { c, r, start, sweep } => Piece::Arc(Arc { centre: shift(c), radius: r.round() as Coord, start: tidy((start + turn).to_degrees()), sweep: (sweep.to_degrees() * 1e6).round() / 1e6 }),
            })
            .collect();
        // Tracks end where the arcs beside them do, to the nanometre.
        for i in 0..out.len() {
            let before = i.checked_sub(1).map(|j| out[j].end());
            let after = out.get(i + 1).map(Piece::start);
            if let Piece::Line(a, b) = &mut out[i] {
                (*a, *b) = (before.unwrap_or(*a), after.unwrap_or(*b));
            }
        }
        // Round a bend the ends are given in the order the route runs.
        let back = b.route.is_empty() && frame.local(at.ends.0).0 > frame.local(at.ends.1).0;
        if back {
            out.reverse();
            out.iter_mut().for_each(|p| *p = p.reversed());
        }
        if let Some(Piece::Line(a, _)) = out.first_mut() {
            *a = at.ends.0;
        }
        if let Some(Piece::Line(_, b)) = out.last_mut() {
            *b = at.ends.1;
        }
        out.retain(|p| p.start() != p.end());
        Some(out)
    }
}

/// `c`, given as how far along the route and how far left of it, laid along the bent `route`:
/// its runs stay parallel to the route round each bend. None where a step across would be within
/// `reach` of where the runs turn with a bend.
fn follow(c: &[P], route: &[(f64, P)], reach: f64) -> Option<Vec<P>> {
    let last = route.len().checked_sub(2)?;
    let dir: Vec<P> = route.windows(2).map(|w| unit(w[0].1, w[1].1)).collect();
    let left = |k: usize| (-dir[k].1, dir[k].0);
    // How far each bend takes a run a unit to its left back along the route.
    let lean: Vec<f64> = dir.windows(2).map(|w| (w[0].0 * w[1].1 - w[0].1 * w[1].0).atan2(w[0].0 * w[1].0 + w[0].1 * w[1].1)).map(|t| (t / 2.0).tan()).collect();
    let seg = |s: f64| (1..=last).take_while(|&k| route[k].0 <= s).last().unwrap_or(0);
    let point = |(s, n): P| {
        let k = seg(s);
        step(step(route[k].1, dir[k], s - route[k].0), left(k), n)
    };
    let corner = |j: usize, n: f64| {
        let (a, b) = (left(j - 1), left(j));
        let d = 1.0 + a.0 * b.0 + a.1 * b.1;
        step(route[j].1, ((a.0 + b.0) / d, (a.1 + b.1) / d), n)
    };
    let mut out = vec![point(*c.first()?)];
    for w in c.windows(2) {
        let (a, b) = (w[0], w[1]);
        let mut add = |p: P, k: usize, way: f64| {
            let q = out[out.len() - 1];
            let ahead = (p.0 - q.0) * dir[k].0 + (p.1 - q.1) * dir[k].1;
            out.push(p);
            way == 0.0 || ahead * way > 0.0
        };
        if (a.1 - b.1).abs() < 1.0 {
            let way = (b.0 - a.0).signum();
            let mut between: Vec<usize> = (1..=last).filter(|&j| route[j].0 > a.0.min(b.0) && route[j].0 < a.0.max(b.0)).collect();
            if way < 0.0 {
                between.reverse();
            }
            for j in between {
                if !add(corner(j, a.1), if way > 0.0 { j - 1 } else { j }, way) {
                    return None;
                }
            }
            if !add(point(b), seg(b.0), way) {
                return None;
            }
        } else {
            let n = a.1.abs().max(b.1.abs());
            if (1..=last).any(|j| (a.0 - route[j].0).abs() < n * lean[j - 1].abs() + reach) {
                return None;
            }
            add(point(b), seg(b.0), 0.0);
        }
    }
    // Where a run goes straight through a corner's place there is nothing to turn.
    out.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 5.0);
    Some(out)
}

/// `c` with a tangent arc of radius `r` in each corner, `off` to its left: both tracks of a pair
/// turn about the same centres, so their gap is the same all the way round.
fn round(c: &[P], r: f64, off: f64) -> Option<Vec<Stroke>> {
    let mut out: Vec<Stroke> = vec![];
    let mut at = c[0];
    let line = |out: &mut Vec<Stroke>, a: P, b: P| {
        let d = unit(a, b);
        let left = (-d.1, d.0);
        if (b.0 - a.0).hypot(b.1 - a.1) > 5.0 {
            out.push(Stroke::Line(step(a, left, off), step(b, left, off)));
        }
    };
    for w in c.windows(3) {
        let (u, v) = (unit(w[0], w[1]), unit(w[1], w[2]));
        let cross = u.0 * v.1 - u.1 * v.0;
        let (turn, s) = (cross.abs().atan2(u.0 * v.0 + u.1 * v.1), cross.signum());
        let t = r * (turn / 2.0).tan();
        let from = step(w[1], u, -t);
        line(&mut out, at, from);
        let centre = step(from, (-u.1, u.0), s * r);
        let lane = r - s * off;
        if lane < 1.0 {
            return None;
        }
        match out.last_mut() {
            // Two corners that meet are one arc.
            Some(Stroke::Arc { c, sweep, .. }) if (c.0 - centre.0).hypot(c.1 - centre.1) < 5.0 && *sweep * s > 0.0 => *sweep += s * turn,
            _ => out.push(Stroke::Arc { c: centre, r: lane, start: (from.1 - centre.1).atan2(from.0 - centre.0), sweep: s * turn }),
        }
        at = step(w[1], v, t);
    }
    line(&mut out, at, c[c.len() - 1]);
    Some(out)
}

/// `c` with its corners cut straight across, `t` back along each side. The first and last corner
/// only with `ends`: teeth turn half as far there as at a tip, so with only the tips cut every
/// turn is the same and both tracks of a pair stay the same length.
fn cut(c: &[P], t: f64, ends: bool) -> Vec<P> {
    if t < 1.0 {
        return c.to_vec();
    }
    let mut out = vec![c[0]];
    for (i, w) in c.windows(3).enumerate() {
        if !ends && (i == 0 || i + 3 == c.len()) {
            out.push(w[1]);
            continue;
        }
        out.extend([step(w[1], unit(w[0], w[1]), -t), step(w[1], unit(w[1], w[2]), t)]);
    }
    out.push(c[c.len() - 1]);
    out.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 5.0);
    // Two cuts that meet in a low bump are one line.
    let bends = |i: usize| {
        let (a, b) = (unit(out[i - 1], out[i]), unit(out[i], out[i + 1]));
        (a.0 * b.1 - a.1 * b.0).abs() > 1e-6
    };
    (0..out.len()).filter(|&i| i == 0 || i + 1 == out.len() || bends(i)).map(|i| out[i]).collect()
}

/// The polyline `c` moved `off` to its left (mitred corners), so a track beside it keeps its gap.
fn sharp(c: &[P], off: f64) -> Option<Vec<Stroke>> {
    let left = |i: usize| {
        let d = unit(c[i], c[i + 1]);
        (-d.1, d.0)
    };
    let last = c.len() - 1;
    let moved: Vec<P> = (0..=last)
        .map(|i| {
            let (x, y) = (left(i.saturating_sub(1)), left(i.min(last - 1)));
            let d = 1.0 + x.0 * y.0 + x.1 * y.1;
            step(c[i], ((x.0 + y.0) / d, (x.1 + y.1) / d), off)
        })
        .collect();
    // A piece that turned round has no room on this side.
    let kept = |i: usize| {
        let (a, b) = (unit(c[i], c[i + 1]), (moved[i + 1].0 - moved[i].0, moved[i + 1].1 - moved[i].1));
        a.0 * b.0 + a.1 * b.1 > 0.0
    };
    (0..last).all(kept).then(|| moved.windows(2).map(|w| Stroke::Line(w[0], w[1])).collect())
}

/// The largest height up to `cap` at which `gain`, which grows with it, is no more than `need`.
pub(super) fn solve(need: f64, cap: f64, gain: impl Fn(f64) -> f64) -> f64 {
    // What is missing or over at each end.
    let mut over = gain(cap) - need;
    if over <= 0.0 {
        return cap;
    }
    let (mut lo, mut hi, mut under) = (0.0, cap, gain(0.0) - need);
    let mut halve = false;
    // To a thousandth of a nanometre. Bumps grow evenly but where their corners change, so a
    // straight line between the ends finds it at once, or halving does.
    while hi - lo > 1e-3 {
        let h = if halve || under >= 0.0 { (lo + hi) / 2.0 } else { (lo - under * (hi - lo) / (over - under)).clamp(lo + 5e-4, hi - 5e-4) };
        let g = gain(h) - need;
        if g.abs() < 1e-3 {
            hi = h;
            break;
        }
        let was = hi - lo;
        if g < 0.0 { (lo, under) = (h, g) } else { (hi, over) = (h, g) }
        halve = hi - lo > was / 2.0;
    }
    hi.round().max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same height as halving all the way, at bends in the line too.
    #[test]
    fn the_height_for_a_gain_is_found() {
        let p = Pattern::new(&TuneOptions::default(), 200_000.0, 0.0);
        for bend in Corners::Rounded.ways() {
            for (k, need) in [(1, 90_000.0), (3, 1_234_567.0), (7, 6_000_001.0), (40, 25_000_000.0)] {
                let gain = |h: f64| p.gain(Bumps::even(bend, k, h, p.run(k, 0.0)));
                let h = solve(need, 5_000_000.0, gain);
                assert!(gain(h - 1.0) <= need && gain(h + 1.0) >= need, "{bend:?} {k} {need}: {h}");
            }
        }
    }

    /// What a long row adds is worked out from a short one; drawn in full it is the same.
    #[test]
    fn a_long_row_adds_what_it_does_drawn_in_full() {
        for style in [Style::Accordion, Style::Sawtooth] {
            for (d, both) in [(0.0, false), (0.0, true), (400_000.0, false), (400_000.0, true)] {
                let mut p = Pattern::new(&TuneOptions { style, ..Default::default() }, 200_000.0, d);
                p.both = both;
                for bend in [Corners::Rounded, Corners::Lines, Corners::Square].into_iter().flat_map(Corners::ways) {
                    for k in 1..24 {
                        let h = 1_000_000.0;
                        let run = p.run(k, 0.0);
                        let caps = vec![h; k];
                        let (fast, full) = (p.gain(Bumps::even(bend, k, h, run)), p.gain(Bumps { bend, k, h, run, caps: &caps, route: &[] }));
                        assert!((fast - full).abs() < 1.0, "{style:?} {d} {both} {:?} {k}: {fast} and {full}", bend.corners);
                    }
                }
            }
        }
    }
}
