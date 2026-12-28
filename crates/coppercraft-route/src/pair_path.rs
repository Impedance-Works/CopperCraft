//! The copper of a steered pair: both tracks of a run, from its lead along the centreline into what
//! it finishes on. See [`crate::live_pair`].

use crate::index::{Field, Ob};
use crate::live_pair::{InteractivePair, Run};
use crate::pair_shape::{beside, beside_arcs, flat, half_pitch, lines};
use crate::search::{self, Piece};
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

    /// The copper of both tracks of a run, positive first. None when a corner does not fit.
    pub(crate) fn pieces(&self, run: &Run) -> Option<[Vec<Piece>; 2]> {
        let mut out = [vec![], vec![]];
        if run.centre.len() >= 2 {
            let s = half_pitch(run.width, run.gap);
            let round = self.opts.corner.arcs().then(|| {
                let all = |_: &Ob| true;
                let f = Field::new(&self.r.ix, run.layer, 1, &self.r.infos[run.layer], self.r.net, &all, &[]);
                let least = s as Coord + run.width;
                search::fillet(&f, &run.centre, self.opts.arc_radius.unwrap_or(4 * run.width).max(least), least)
            });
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
