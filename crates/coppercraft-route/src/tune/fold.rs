//! The folded run of a trombone: how many runs, how long, and where along the route.
//!
//! The track steps aside to the outermost run, folds across in long runs that lie along its own
//! line, a pitch apart and joined by U-turns at the two ends, and steps back. With `n` runs of
//! length `l` the net gains `(n - 1) l` less what the corners cut, so the number of runs is
//! picked first and their length then trimmed to the target.

use super::shape::{Bend, Bumps, Pattern};

/// The shortest a run is, in pitches: the ones in the middle are still as long as half a pitch.
const SHORTEST: f64 = 2.5;
/// The most pairs of runs a trombone is given.
const MOST: usize = 60;
/// How many places a fold that does not fit is not tried again in larger numbers.
const TRIES: usize = 24;
/// How finely the places along the room are looked through.
const SPOTS: usize = 64;

/// Where a trombone may go.
pub(super) struct Room {
    /// Its runs and corners stay inside this stretch.
    pub zone: (f64, f64),
    /// The longest its runs may be.
    pub longest: f64,
    /// Put by hand: where it starts, and whether it grows up the track or down it.
    pub start: Option<(f64, bool)>,
    /// Else where its middle would best be.
    pub about: f64,
    /// The most its outermost run stands out; none for as many runs as the target needs.
    pub widest: Option<f64>,
}

/// A trombone that keeps clear of everything, and whatever was drawn for it.
pub(super) struct Folded<T> {
    pub runs: usize,
    pub x0: f64,
    pub run: f64,
    /// How far the first run stands out.
    pub top: f64,
    pub gain: f64,
    pub full: bool,
    pub drawn: T,
}

/// The least a trombone of this pitch adds: three runs as short as they come.
pub(super) fn least(p: &Pattern, bend: Bend) -> f64 {
    p.gain(p.folded(bend, 1, SHORTEST * p.u))
}

/// The trombone that adds `need`, or the one that comes nearest from below. `draw` gives what
/// the bumps starting at a place add, and their copper, when they are clear of everything.
pub(super) fn fold<T>(p: &Pattern, bend: Bend, room: &Room, need: f64, mut draw: impl FnMut(Bumps<'static>, f64) -> Option<(f64, T)>) -> Option<Folded<T>> {
    let inset = p.inset(bend, p.u * 2.0);
    let (lo, hi) = (room.zone.0 + inset, room.zone.1 - inset);
    let shortest = SHORTEST * p.u;
    let longest = room.longest.min(hi - lo + 1.0);
    if longest < shortest {
        return None;
    }
    // A pair's amplitude is that of one of its tracks, half the gap in or out of the middle.
    let cap = room.widest.map_or(MOST, |a| (((a + p.d / 2.0 + 1.0) / p.top(1)).floor().min(MOST as f64)) as usize);
    let gain = |m: usize, run: f64| p.gain(p.folded(bend, m, run));
    let spots = |run: f64| -> Vec<f64> {
        if let Some((from, up)) = room.start {
            return vec![if up { from } else { from - run }];
        }
        let last = (hi - run).max(lo);
        let mut out = vec![(room.about - run / 2.0).clamp(lo, last), lo, last];
        let step = ((last - lo) / SPOTS as f64).max(p.u);
        out.extend((1..SPOTS).map(|i| lo + i as f64 * step).take_while(|x| *x < last));
        out.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        out
    };
    // A run that adds `need`, its length corrected by what the drawn copper really adds.
    let mut at = |m: usize, mut run: f64, exact: bool| -> Option<Folded<T>> {
        // A nanometre over, so rounding the points does not leave it short.
        let aim = need + 1.0;
        let (first, mut got) = spots(run).into_iter().find_map(|x0| draw(p.folded(bend, m, run), x0).map(|d| (x0, d)))?;
        let mut x0 = first;
        for _ in 0..6 {
            if !exact || (got.0 - aim).abs() < 0.75 {
                break;
            }
            let next = (run + (aim - got.0) / (2 * m) as f64).clamp(shortest, longest);
            let Some((x, d)) = spots(next).into_iter().find_map(|x| draw(p.folded(bend, m, next), x).map(|d| (x, d))) else { break };
            if (next - run).abs() < 0.25 {
                break;
            }
            (run, x0, got) = (next, x, d);
        }
        let full = need < f64::MAX && got.0 >= need - 1_000.0;
        Some(Folded { runs: 2 * m + 1, x0, run, top: p.top(m), gain: got.0, full, drawn: got.1 })
    };
    let trim = |m: usize| {
        let (a, b) = (gain(m, shortest), gain(m, longest));
        (shortest + (need + 1.0 - a) * (longest - shortest) / (b - a).max(1.0)).clamp(shortest, longest)
    };
    if cap == 0 || need < f64::MAX && gain(1, shortest) > need + 1_000.0 {
        return None;
    }
    // As many runs as the width given holds, trimmed to the target; else as few as reach it.
    let order: Vec<usize> = if need == f64::MAX {
        vec![]
    } else if room.widest.is_some() {
        (1..=cap).rev().filter(|&m| gain(m, shortest) <= need + 1_000.0 && gain(m, longest) >= need - 1.0).collect()
    } else {
        (1..=cap).filter(|&m| gain(m, longest) >= need - 1.0 && gain(m, shortest) <= need + 1_000.0).collect()
    };
    for m in order.into_iter().take(TRIES) {
        if let Some(f) = at(m, trim(m), true).filter(|f| f.full) {
            return Some(f);
        }
    }
    // Nothing reaches it: the most that is clear.
    let mut best: Option<Folded<T>> = None;
    let mut failed = 0;
    for m in 1..=cap {
        // More runs only overshoot the target from here.
        if need < f64::MAX && gain(m, shortest) > need + 1_000.0 {
            break;
        }
        let most = if need < f64::MAX { trim(m) } else { longest };
        if best.as_ref().is_some_and(|b| gain(m, most) <= b.gain) {
            continue;
        }
        let mut found = at(m, most, false);
        if found.is_none() {
            let (mut a, mut b) = (shortest, most);
            found = at(m, a, false);
            for _ in 0..7 {
                if found.is_none() {
                    break;
                }
                let mid = (a + b) / 2.0;
                match at(m, mid, false) {
                    Some(f) => (a, found) = (mid, Some(f)),
                    None => b = mid,
                }
            }
        }
        match found {
            Some(f) => {
                failed = 0;
                if best.as_ref().is_none_or(|b| f.gain > b.gain + 1.0) {
                    best = Some(f);
                }
            }
            None => {
                failed += 1;
                if failed == 2 {
                    break;
                }
            }
        }
    }
    best.filter(|b| b.gain >= 1.0)
}
