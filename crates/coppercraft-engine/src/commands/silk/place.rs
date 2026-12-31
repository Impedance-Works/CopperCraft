//! Where each text stands beside its part. Every spot has a cost: near its part, centred on a side
//! and along the part is cheap, and so is standing as the texts of matching parts beside it do. Texts move,
//! alone or with their matching ones, for as long as that makes the whole cheaper, so a second run
//! has nothing left to do.

use super::callout::bands;
use super::space::{self, Hull, Space};
use super::{Label, Ways};
use coppercraft_model::geom::{Coord, Rect, mm, pt};
use coppercraft_model::pcb::{Board, Component, Kind, Text};
use coppercraft_shapes::Place;
use std::collections::HashMap;

/// Gap between a text and its own part.
const GAP: Coord = 150_000;
/// Each step further out.
const STEP: Coord = 250_000;
/// So many steps out before a text gets a line to its part, or without lines is given up.
const STEPS: [Coord; 2] = [6, 12];
/// A text that is already further from its part than this needs a new place.
const FAR: Coord = 2_500_000;
/// Matching parts in line no further apart than this have their texts alike.
const ALIKE: Coord = 15_000_000;

// What a spot costs, where a millimetre from the part is 1.
/// Across a long part.
const ACROSS: f64 = 1.0;
const ODD: f64 = 3.0;
const SMALLER: f64 = 1.5;
const CORNER: f64 = 0.7;
const SLID: f64 = 0.3;
const ON_ROUTES: f64 = 0.5;
const UNLIKE: f64 = 0.35;
const NEARER_ANOTHER: f64 = 8.0;
const NOWHERE: f64 = 30.0;
/// A part this many times taller than wide has its text read upwards, alongside it. One with two pads
/// goes by those, as its outline can be near square.
const TALL: f64 = 1.4;
/// A move has to save this much.
const WORTH: f64 = 0.1;

/// A part's text turned to read left to right on the board, or upwards with `extra` 90, and
/// `height` tall. No stroke gets thinner than `thinnest` half widths.
pub(super) fn turned(c: &Component, t: &Text, extra: f64, height: Coord, thinnest: Coord) -> Option<(Text, Hull)> {
    let pl = c.placement;
    let mut t = t.clone();
    t.angle = (if pl.mirror { 180.0 + pl.rotation - extra } else { extra - pl.rotation }).rem_euclid(360.0);
    if height < t.height {
        t.stroke = t.stroke.min((t.stroke * height / t.height).max(2 * thinnest));
        t.width = t.width.map(|w| (w * height / t.height).max(1));
        t.height = height;
    }
    let hull = space::text_hull(&t, Place::of(c))?;
    Some((t, hull))
}

/// The spots round `about` for a text of that size, `gap` away: the middles of the sides, the
/// corners, then along each side.
fn round(about: Rect, w: Coord, h: Coord, gap: Coord) -> Vec<Rect> {
    let c = about.centre();
    let at = |x: Coord, y: Coord| Rect { min: pt(x, y), max: pt(x + w, y + h) };
    let (above, below, right, left) = (about.max.y + gap, about.min.y - gap - h, about.max.x + gap, about.min.x - gap - w);
    let mut out = vec![at(c.x - w / 2, above), at(right, c.y - h / 2), at(c.x - w / 2, below), at(left, c.y - h / 2), at(right, above), at(left, above), at(right, below), at(left, below)];
    for n in 1..=4 {
        let (dx, dy) = (n * w / 4, n * h / 2);
        out.extend([at(c.x - w / 2 + dx, above), at(c.x - w / 2 - dx, above), at(c.x - w / 2 + dx, below), at(c.x - w / 2 - dx, below)]);
        out.extend([at(right, c.y - h / 2 + dy), at(right, c.y - h / 2 - dy), at(left, c.y - h / 2 + dy), at(left, c.y - h / 2 - dy)]);
    }
    out
}

/// The usual spots beside a part for a text `w` by `h`, nearest first.
pub(super) fn beside(about: Rect, w: Coord, h: Coord) -> impl Iterator<Item = Rect> {
    (0..=STEPS[1]).flat_map(move |step| round(about, w, h, GAP + step * STEP))
}

/// One way to write a label's text: as it was, upright or turned, at one of the sizes.
struct Form {
    text: Text,
    hull: Hull,
    turned: bool,
    cost: f64,
}

/// Where a label stands: the number of its form, and the room it takes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Spot {
    form: usize,
    pub(super) hull: Hull,
}

/// How a text stands to its part, to compare with a matching part's.
#[derive(Clone, Copy)]
struct Stand {
    /// -1, 0 or 1 across and up: beyond the part on that side, or level with it.
    side: (i8, i8),
    turned: bool,
    /// From the middle where it is level with the part, else from the part's edge.
    off: (Coord, Coord),
}

impl Stand {
    fn of(about: Rect, r: Rect, turned: bool) -> Stand {
        let axis = |lo: Coord, hi: Coord, a: Coord, b: Coord| if a >= hi { (1, a - hi) } else if b <= lo { (-1, lo - b) } else { (0, (a + b - lo - hi) / 2) };
        let (x, y) = (axis(about.min.x, about.max.x, r.min.x, r.max.x), axis(about.min.y, about.max.y, r.min.y, r.max.y));
        Stand { side: (x.0, y.0), turned, off: (x.1, y.1) }
    }

    fn like(&self, o: &Stand) -> bool {
        self.side == o.side && self.turned == o.turned && (self.off.0 - o.off.0).abs() < 100_000 && (self.off.1 - o.off.1).abs() < 100_000
    }

    /// What it costs, beside a part that is `tall` or not. The best is level with the long side: above
    /// a wide part, or to the left of a tall one, which is above it once the board is turned to read.
    fn cost(&self, tall: bool) -> f64 {
        let (above, below, right, left) = if tall { (0.15, 0.2, 0.05, 0.0) } else { (0.0, 0.1, 0.05, 0.15) };
        let far = |d: Coord| d as f64 / mm(1.0) as f64;
        let slid = |d: Coord| if d.abs() < 60_000 { 0.0 } else { SLID + 0.2 * far(d.abs()) };
        match self.side {
            (0, 0) => ODD,
            (0, up) => far(self.off.1) + slid(self.off.0) + if up > 0 { above } else { below },
            (across, 0) => far(self.off.0) + slid(self.off.1) + if across > 0 { right } else { left },
            (across, up) => CORNER + far(self.off.0).hypot(far(self.off.1)) + if across > 0 { 0.0 } else { 0.05 } + if up > 0 { 0.0 } else { 0.1 },
        }
    }
}

pub(super) struct Placer<'a> {
    pub(super) labels: &'a [Label],
    pub(super) space: Space,
    pub(super) ways: Ways<'a>,
    /// For each label the forms it can take, the one it has first; none for a label that stays.
    forms: Vec<Vec<Form>>,
    /// The spots each label can be read at, whatever other texts are there, cheapest first.
    rooms: Vec<Vec<(f64, Spot)>>,
    /// Whether each label's part is taller than wide.
    tall: Vec<bool>,
    /// Where each label is, if it has a place.
    pub(super) at: Vec<Option<Spot>>,
    /// The labels of the matching parts next to each one's.
    likes: Vec<Vec<usize>>,
    groups: Vec<Vec<usize>>,
}

impl<'a> Placer<'a> {
    /// `mine` are the labels to place, and `space` has all the others.
    pub(super) fn new(b: &Board, labels: &'a [Label], space: Space, ways: Ways<'a>, mine: &[usize], floor: Coord, thinnest: Coord) -> Placer<'a> {
        let mut p = Placer { labels, space, ways, forms: labels.iter().map(|_| vec![]).collect(), rooms: vec![vec![]; labels.len()], tall: vec![false; labels.len()], at: vec![None; labels.len()], likes: vec![vec![]; labels.len()], groups: vec![] };
        for &n in mine {
            let l = &labels[n];
            p.forms[n] = forms(&b.components[l.part], l, ways.callouts.then_some(floor), thinnest);
            let about = p.about(n);
            p.tall[n] = tall(&b.components[l.part], about);
            p.rooms[n] = p.room(n);
            let now = Spot { form: 0, hull: l.hull };
            if !ways.again && p.fits(n, &now).is_some() {
                p.put(n, now);
            }
        }
        p.match_up(b, mine);
        p
    }

    /// Link each label of `mine` to those of the matching parts next to it in its row and column.
    fn match_up(&mut self, b: &Board, mine: &[usize]) {
        let mut kinds: HashMap<_, Vec<usize>> = HashMap::new();
        for &n in mine {
            let l = &self.labels[n];
            let c = &b.components[l.part];
            if self.space.bodies[l.part].is_some() {
                kinds.entry((c.footprint.name.as_str(), (c.placement.rotation * 10.0).round() as i64 % 1800, l.side, l.comment)).or_default().push(n);
            }
        }
        let mut kinds: Vec<Vec<usize>> = kinds.into_values().filter(|k| k.len() > 1).collect();
        kinds.sort_unstable();
        for kind in &kinds {
            let middles: Vec<_> = kind.iter().map(|&n| self.about(n).centre()).collect();
            for upright in [false, true] {
                let (across, along): (Vec<Coord>, Vec<Coord>) = middles.iter().map(|m| if upright { (m.x, m.y) } else { (m.y, m.x) }).unzip();
                let band = bands(&across, 100_000);
                let mut order: Vec<usize> = (0..kind.len()).collect();
                order.sort_by_key(|&i| (band[i], along[i]));
                for w in order.windows(2).filter(|w| band[w[0]] == band[w[1]] && along[w[1]] - along[w[0]] <= ALIKE) {
                    self.likes[kind[w[0]]].push(kind[w[1]]);
                    self.likes[kind[w[1]]].push(kind[w[0]]);
                }
            }
        }
        let mut seen = vec![false; self.labels.len()];
        for &n in mine {
            let mut group = vec![];
            let mut next = vec![n];
            while let Some(m) = next.pop() {
                if !std::mem::replace(&mut seen[m], true) {
                    group.push(m);
                    next.extend(&self.likes[m]);
                }
            }
            if group.len() > 1 {
                group.sort_unstable();
                self.groups.push(group);
            }
        }
    }

    /// The box of the part a label is of.
    fn about(&self, n: usize) -> Rect {
        let part = self.labels[n].part;
        self.space.bodies[part].map_or(self.space.courtyards[part].bbox, |b| b.bbox)
    }

    pub(super) fn text(&self, n: usize, spot: &Spot) -> &Text {
        &self.forms[n][spot.form].text
    }

    fn put(&mut self, n: usize, spot: Spot) {
        let l = &self.labels[n];
        self.space.set_down(l.side, spot.hull, l.part, n);
        self.at[n] = Some(spot);
    }

    pub(super) fn take(&mut self, n: usize) -> Option<Spot> {
        self.space.lift(n);
        self.at[n].take()
    }

    fn take_all(&mut self, labels: &[usize]) {
        for &n in labels {
            self.take(n);
        }
    }

    pub(super) fn put_back(&mut self, n: usize, spot: Option<Spot>) {
        self.take(n);
        if let Some(spot) = spot {
            self.put(n, spot);
        }
    }

    /// The label has its place for good.
    pub(super) fn leave(&mut self, n: usize) {
        self.forms[n].clear();
        self.at[n] = None;
        for m in std::mem::take(&mut self.likes[n]) {
            self.likes[m].retain(|&o| o != n);
        }
        self.groups.iter_mut().for_each(|g| g.retain(|&m| m != n));
        self.groups.retain(|g| g.len() > 1);
    }

    fn stand(&self, n: usize, spot: &Spot) -> Stand {
        Stand::of(self.about(n), spot.hull.bbox, self.forms[n][spot.form].turned)
    }

    /// What a spot costs whatever else stands where.
    fn cost(&self, n: usize, spot: &Spot) -> f64 {
        let tall = self.tall[n];
        let form = &self.forms[n][spot.form];
        self.stand(n, spot).cost(tall) + form.cost + if form.turned == tall { 0.0 } else { ACROSS }
    }

    /// What it costs a label to stand otherwise than its matching ones.
    fn unlike(&self, n: usize, spot: &Spot) -> f64 {
        let stand = self.stand(n, spot);
        self.likes[n].iter().filter(|&&m| self.at[m].is_some_and(|s| !self.stand(m, &s).like(&stand))).count() as f64 * UNLIKE
    }

    /// What a spot costs for what is round it, or none where the label cannot be read. Other texts
    /// do not count, as they can move aside.
    fn open(&self, n: usize, spot: &Spot) -> Option<f64> {
        let (l, h) = (&self.labels[n], &spot.hull);
        if self.ways.callouts && Hull::rect(self.about(n)).distance(h) > FAR as f64 || !self.space.open(l.side, h, l.part, false) {
            return None;
        }
        let own = self.space.nearest(l.side, h, l.part);
        let routes = if self.space.open(l.side, h, l.part, true) { 0.0 } else { ON_ROUTES };
        (own || self.ways.again).then_some(routes + if own { 0.0 } else { NEARER_ANOTHER })
    }

    /// The same, clear of the other texts too.
    fn fits(&self, n: usize, spot: &Spot) -> Option<f64> {
        if self.free(n, spot) { self.open(n, spot) } else { None }
    }

    /// Every spot a label can be read at, whatever other texts are there, cheapest first.
    fn room(&self, n: usize) -> Vec<(f64, Spot)> {
        let about = self.about(n);
        let mut out = vec![];
        for (form, f) in self.forms[n].iter().enumerate().skip(1) {
            for step in 0..=STEPS[usize::from(!self.ways.callouts)] {
                let spots = round(about, f.hull.bbox.width(), f.hull.bbox.height(), GAP + step * STEP).into_iter().map(|r| Spot { form, hull: f.hull.moved(r.min - f.hull.bbox.min) });
                out.extend(spots.filter_map(|s| Some((self.open(n, &s)? + self.cost(n, &s), s))));
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// Draw a line of a callout, which takes room from the texts near it.
    pub(super) fn draw(&mut self, side: usize, hull: Hull, half: Coord, part: usize) {
        self.space.ink(side, hull, half, part);
        for n in 0..self.labels.len() {
            let mut room = std::mem::take(&mut self.rooms[n]);
            let l = &self.labels[n];
            let near = |s: &Spot| s.hull.bbox.inflate(mm(1.0)).intersects(&hull.bbox);
            room.retain(|(_, s)| l.side != side || !near(s) || self.space.open(side, &s.hull, l.part, false));
            self.rooms[n] = room;
        }
    }

    /// The spots of a label that cost less than `than`, cheapest first.
    fn spots(&self, n: usize, than: f64) -> Vec<(f64, Spot)> {
        // Text made smaller for want of room is not made smaller still for a nicer spot.
        let least = self.at[n].map_or(0, |s| self.forms[n][s.form].text.height);
        let cheap = self.rooms[n].iter().take_while(|s| s.0 < than).filter(|(_, s)| self.forms[n][s.form].text.height >= least);
        let mut out: Vec<(f64, Spot)> = cheap.map(|(cost, s)| (cost + self.unlike(n, s), *s)).filter(|s| s.0 < than).collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// Whether other texts leave room for a label there.
    fn free(&self, n: usize, spot: &Spot) -> bool {
        self.space.apart(self.labels[n].side, &spot.hull, 0, self.labels[n].part)
    }

    /// The cheapest spot that costs less than `than`.
    fn best(&self, n: usize, than: f64) -> Option<Spot> {
        self.spots(n, than).into_iter().map(|s| s.1).find(|s| self.free(n, s))
    }

    /// Move one label to a better spot. Returns whether it did.
    pub(super) fn improve(&mut self, n: usize) -> bool {
        if self.forms[n].is_empty() {
            return false;
        }
        let now = self.at[n];
        self.space.lift(n);
        let cost = now.and_then(|s| Some(self.fits(n, &s)? + self.cost(n, &s) + self.unlike(n, &s)));
        let found = self.best(n, cost.map_or(NOWHERE, |c| c - WORTH));
        if let Some(spot) = found.or(now) {
            self.put(n, spot);
        }
        found.is_some()
    }

    /// What a group costs as it stands, each pair of matching labels counted once.
    fn total(&self, group: &[usize]) -> f64 {
        group.iter().map(|&n| self.at[n].map_or(NOWHERE, |s| self.cost(n, &s) + self.unlike(n, &s) / 2.0 + self.open(n, &s).unwrap_or(NOWHERE))).sum()
    }

    /// Move a group of matching labels to the same spot of each one's part, where that is better.
    fn together(&mut self, group: &[usize]) -> bool {
        let mut least = self.total(group) - WORTH;
        let start: Vec<Option<Spot>> = group.iter().map(|&n| self.at[n]).collect();
        let mut best: Option<Vec<Option<Spot>>> = None;
        for turned in [false, true] {
            for step in 0..=3 {
                for side in 0..8 {
                    let spot = |p: &Self, n: usize| {
                        let least = p.at[n].map_or(0, |s| p.forms[n][s.form].text.height);
                        let (form, f) = p.forms[n].iter().enumerate().skip(1).find(|(_, f)| f.turned == turned && f.text.height >= least)?;
                        let size = f.hull.bbox;
                        let r = round(p.about(n), size.width(), size.height(), GAP + step * STEP)[side];
                        Some(Spot { form, hull: f.hull.moved(r.min - size.min) })
                    };
                    let spots: Vec<Option<Spot>> = group.iter().map(|&n| spot(self, n)).collect();
                    if group.iter().zip(&spots).map(|(&n, s)| s.map_or(0.0, |s| self.cost(n, &s))).sum::<f64>() * 0.5 >= least {
                        continue;
                    }
                    self.take_all(group);
                    for (&n, s) in group.iter().zip(&spots) {
                        self.put_back(n, s.filter(|s| self.fits(n, s).is_some()));
                    }
                    // The ones with no room there stay, or find another.
                    for (&n, was) in group.iter().zip(&start) {
                        if self.at[n].is_none() {
                            let spot = was.filter(|s| self.fits(n, s).is_some()).or_else(|| self.best(n, NOWHERE));
                            self.put_back(n, spot);
                        }
                    }
                    let total = self.total(group);
                    if total < least {
                        least = total - WORTH;
                        best = Some(group.iter().map(|&n| self.at[n]).collect());
                    }
                    self.take_all(group);
                    group.iter().zip(&start).for_each(|(&n, s)| self.put_back(n, *s));
                }
            }
        }
        let Some(best) = best else { return false };
        self.take_all(group);
        group.iter().zip(best).for_each(|(&n, s)| self.put_back(n, s));
        true
    }

    /// Give a label with no place one that other labels can make room for.
    fn push_in(&mut self, n: usize) -> bool {
        let l = &self.labels[n];
        let mut tries = 0;
        for (_, spot) in self.spots(n, NOWHERE) {
            let others = self.space.touching(l.side, &spot.hull, l.part);
            if others.len() > 2 || others.iter().any(|&m| self.forms[m].is_empty()) {
                continue;
            }
            tries += 1;
            if tries > 20 {
                break;
            }
            let was: Vec<Option<Spot>> = others.iter().map(|&m| self.take(m)).collect();
            self.put(n, spot);
            let housed = others.iter().all(|&m| {
                let spot = self.best(m, NOWHERE);
                self.put_back(m, spot);
                spot.is_some()
            });
            if housed {
                return true;
            }
            self.take(n);
            self.take_all(&others);
            others.iter().zip(was).for_each(|(&m, s)| self.put_back(m, s));
        }
        false
    }

    /// Move labels until no move makes things better. Returns the ones with no place.
    pub(super) fn settle(&mut self) -> Vec<usize> {
        let mine: Vec<usize> = (0..self.labels.len()).filter(|&n| !self.forms[n].is_empty()).collect();
        for _ in 0..20 {
            let mut changed = false;
            for group in self.groups.clone() {
                changed |= self.together(&group);
            }
            for &n in &mine {
                changed |= self.improve(n);
            }
            if !changed {
                for &n in &mine {
                    changed |= self.at[n].is_none() && self.push_in(n);
                }
            }
            if !changed {
                break;
            }
        }
        mine.into_iter().filter(|&n| self.at[n].is_none()).collect()
    }
}

/// Whether a part's text best reads upwards; see [`TALL`].
fn tall(c: &Component, about: Rect) -> bool {
    let pads: Vec<_> = c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(c.placement.xf().apply(p.at)) } else { None }).collect();
    match pads[..] {
        [a, b] if a != b => (a.y - b.y).abs() > (a.x - b.x).abs(),
        _ => about.height() as f64 > TALL * about.width() as f64,
    }
}

/// The forms a label can take: as it is, then upright and turned at each size down to `floor`.
fn forms(c: &Component, l: &Label, floor: Option<Coord>, thinnest: Coord) -> Vec<Form> {
    let height = l.text.height;
    let mut sizes = vec![height];
    sizes.extend(floor.into_iter().flat_map(|f| [(height * 17 / 20).max(f), f]).filter(|&h| h < height));
    sizes.dedup();
    let all: Vec<Form> = sizes.iter().enumerate().flat_map(|(n, &h)| [0.0, 90.0].map(|extra| (n, h, extra))).filter_map(|(n, h, extra)| {
        let (text, hull) = turned(c, &l.text, extra, h, thinnest)?;
        Some(Form { text, hull, turned: extra > 0.0, cost: n as f64 * SMALLER })
    }).collect();
    let as_is = all.iter().take(2).find(|f| { let d = (f.text.angle - l.text.angle).rem_euclid(360.0); d.min(360.0 - d) < 0.1 });
    let (turned, cost) = as_is.map_or((true, ODD), |f| (f.turned, f.cost));
    std::iter::once(Form { text: l.text.clone(), hull: l.hull, turned, cost }).chain(all).collect()
}
