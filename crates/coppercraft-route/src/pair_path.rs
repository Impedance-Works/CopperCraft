//! The copper of a steered pair: both tracks of a run, from its lead along the centreline into what
//! it finishes on. See [`crate::live_pair`].

use crate::index::{Field, Ob};
use crate::live_pair::{InteractivePair, Run};
use crate::pair_lead::{Lane, Lead};
use crate::pair_shape::{beside, beside_arcs, flat, half_pitch, lines};
use crate::search::{self, Piece};
use crate::shove::length;
use coppercraft_drc::world::{Shape, distance};
use coppercraft_geom::{Coord, Point};

impl InteractivePair {
    /// Where the two tracks of a run end now.
    pub(crate) fn run_ends(&self, run: &Run) -> Option<[Point; 2]> {
        if run.centre.is_empty() {
            return Some(run.ends);
        }
        let end = |list: &Vec<Piece>| list.last().map(|p| match p {
            Piece::Line(_, b) => *b,
            Piece::Arc(a) => a.end_point(),
        });
        let sides = self.pieces(run)?;
        Some([end(&sides[0])?, end(&sides[1])?])
    }

    /// The centreline with its arcs, when the run has round corners.
    fn rounded(&self, run: &Run) -> Option<Vec<Piece>> {
        let radius = run.round?;
        let all = |_: &Ob| true;
        let f = Field::new(&self.r.ix, run.layer, 1, &self.r.infos[run.layer], self.r.net, &all, &[]);
        let least = half_pitch(run.width, run.gap) as Coord + run.width;
        Some(search::fillet(&f, &run.centre, radius.max(least), least, &run.sharp))
    }

    /// Keep sharp each corner where the arc of either track would run into something in `lane`.
    pub(crate) fn fit(&self, run: &mut Run, lane: &Lane) {
        let (Some(round), Some(sides)) = (self.rounded(run), self.pieces(run)) else { return };
        for (i, side) in sides.iter().enumerate() {
            let f = lane.track(i, lane.walls);
            for p in side {
                let Piece::Arc(a) = p else { continue };
                if flat(p).windows(2).all(|w| f.clear(w[0], w[1])) {
                    continue;
                }
                // The same arc on the centreline, and the corner it rounds.
                let Some(c) = round.iter().find_map(|q| match q {
                    Piece::Arc(c) if c.centre == a.centre && c.start == a.start && c.sweep == a.sweep => Some(Point::polar(c.centre, c.radius, c.start + c.sweep / 2.0)),
                    _ => None,
                }) else {
                    continue;
                };
                run.sharp.extend(run.centre.iter().copied().min_by_key(|v| v.distance(c) as i64));
            }
        }
    }

    /// A track of the run lies over itself on its way from a pad or into one.
    pub(crate) fn doubles(&self, run: &Run) -> bool {
        let Some(sides) = self.pieces(run) else { return false };
        let loose = |l: &Option<Lead>, i: usize| l.as_ref().map_or(0.0, |l| length(&l.paths[i]));
        joined(sides).iter().enumerate().any(|(i, path)| {
            let (first, last) = (loose(&run.lead, i), length(path) - loose(&run.tail, i));
            let mut gone = 0.0;
            let segs: Vec<(f64, f64, Shape)> = path.windows(2).map(|w| {
                let from = gone;
                gone += w[0].distance(w[1]);
                (from, gone, Shape::capsule(w[0], w[1], run.width))
            }).collect();
            // Pieces that near each other round a bend are not over each other.
            let far = 3.0 * run.width as f64;
            segs.iter().enumerate().any(|(k, a)| segs[k + 1..].iter().any(|b| (a.0 < first || b.1 > last) && b.0 - a.1 > far && distance(&a.2, &b.2).0 <= 0.0))
        })
    }

    /// The copper of both tracks of a run, positive first. None when a corner does not fit.
    pub(crate) fn pieces(&self, run: &Run) -> Option<[Vec<Piece>; 2]> {
        let mut out = [vec![], vec![]];
        if run.centre.len() >= 2 {
            let s = half_pitch(run.width, run.gap);
            let round = self.rounded(run);
            for (i, list) in out.iter_mut().enumerate() {
                let side = if (i == 0) == run.left { s } else { -s };
                // The mitred path also says when a segment is too short for its corners.
                let sharp = beside(&run.centre, side)?;
                *list = match &round {
                    Some(c) => beside_arcs(c, side),
                    None => lines(&sharp),
                };
                if let Some(l) = &run.lead {
                    join(list, &l.paths[i], true);
                }
                if let Some(l) = &run.tail {
                    join(list, &l.paths[i], false);
                }
            }
        }
        for (list, path) in out.iter_mut().zip(run.alone.iter().flatten()) {
            list.extend(lines(path));
        }
        Some(out.map(straighten))
    }
}

/// The points of both tracks, end to end.
pub(crate) fn joined(sides: [Vec<Piece>; 2]) -> [Vec<Point>; 2] {
    sides.map(|list| {
        let mut out: Vec<Point> = vec![];
        for p in &list {
            out.extend(flat(p).into_iter().skip(usize::from(!out.is_empty())));
        }
        out
    })
}

/// Put a lead (from its pad) before the pieces, or turned round after them, ends meeting exactly.
fn join(list: &mut Vec<Piece>, path: &[Point], front: bool) {
    let Some(&meet) = path.last() else { return };
    let mut lead = lines(path);
    if front {
        if let Some(Piece::Line(a, _)) = list.first_mut() {
            *a = meet;
        }
        lead.append(list);
        *list = lead;
    } else {
        if let Some(Piece::Line(_, b)) = list.last_mut() {
            *b = meet;
        }
        list.extend(lines(&path.iter().rev().copied().collect::<Vec<_>>()));
    }
}

/// Lines that run on straight (to the nanometre a rounded corner is off) become one.
fn straighten(list: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = vec![];
    for p in list {
        if let (Some(Piece::Line(a, b)), Piece::Line(_, c)) = (out.last_mut(), &p) {
            let (v, w) = (*c - *a, *b - *a);
            if w.dot(*c - *b) > 0 && (v.cross(w) as f64).abs() <= 1.5 * v.length() {
                *b = *c;
                continue;
            }
        }
        out.push(p);
    }
    out
}
