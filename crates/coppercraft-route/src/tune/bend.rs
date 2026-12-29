//! Making one editable length tuning pattern across an explicit run of tracks, which may turn a
//! bend: the run is put back as a segmented base and drawn by the same redraw as any pattern.

use super::pattern::not_owned;
use super::redraw::{Redraw, redraw};
use super::{PatternOptions, Seg, TuneOptions, segs};
use crate::index::Index;
use coppercraft_drc::world::{Shape, distance};
use coppercraft_drc::{ItemRef, net_length};
use coppercraft_geom::{Coord, Point, Rect};
use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, Kind, NetId};
use coppercraft_model::tuning::{Lane, Straight, TargetFrom, Tuning, TuningSettings, TuningSize};
use std::collections::HashMap;

/// Points this close are one joint.
const JOIN: f64 = 10.0;
/// A cell of the endpoint index: wider than twice `JOIN` (10nm), so points that meet are in the
/// same or a neighbouring cell.
const CELL: i64 = 21;
/// How far off a track a given point may be.
const ON: f64 = 1_000.0;

/// A tuning pattern made across one run of tracks.
#[derive(Debug, Clone, PartialEq)]
pub struct RunTuned {
    pub pattern: Id,
    /// The tracks of the run the pattern took the place of.
    pub replaced: Vec<Id>,
    /// Copper the redraw added.
    pub new_ids: Vec<Id>,
    pub before: Coord,
    pub after: Coord,
    pub target: Coord,
    pub short: Coord,
    pub bumps: usize,
}

fn at(p: Point) -> String {
    format!("({:.3}mm, {:.3}mm)", p.x as f64 / 1e6, p.y as f64 / 1e6)
}

fn dist_to(s: &Seg, p: Point) -> f64 {
    let (dx, dy) = ((s.b.x - s.a.x) as f64, (s.b.y - s.a.y) as f64);
    let (px, py) = ((p.x - s.a.x) as f64, (p.y - s.a.y) as f64);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { ((px * dx + py * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (px - t * dx).hypot(py - t * dy)
}

/// The endpoints `a` and `b` share, if they meet at just one.
fn shared(a: &Seg, b: &Seg) -> Result<Option<(Point, Point)>, String> {
    let mut hits = vec![];
    for p in [a.a, a.b] {
        for q in [b.a, b.b] {
            if p.distance(q) <= JOIN {
                hits.push((p, q));
            }
        }
    }
    match hits.len() {
        0 => Ok(None),
        1 => Ok(Some(hits[0])),
        _ => Err(format!("ambiguous tuning run: tracks {} and {} meet at both ends", a.id.0, b.id.0)),
    }
}

fn cell(p: Point) -> (i64, i64) {
    (p.x.div_euclid(CELL), p.y.div_euclid(CELL))
}

fn endpoint(s: &Seg, slot: u8) -> Point {
    if slot == 0 { s.a } else { s.b }
}

/// The unique path of track indices from `start` to `end` in the net's tracks, walked through
/// local endpoints on one layer. A branch, a cycle or a disconnect is refused before any change.
fn path_between(segs: &[Seg], start: usize, end: usize) -> Result<Vec<usize>, String> {
    if segs[start].layer != segs[end].layer {
        return Err(format!("the tuning run changes layer at track {}: tracks {} and {} are on different layers (a pattern stays on one layer: tune each layer separately)", segs[end].id.0, segs[start].id.0, segs[end].id.0));
    }
    let layer = segs[start].layer;
    let mut index: HashMap<(usize, i64, i64), Vec<(usize, u8)>> = HashMap::new();
    for (i, s) in segs.iter().enumerate() {
        for (slot, p) in [(0u8, s.a), (1u8, s.b)] {
            let (cx, cy) = cell(p);
            index.entry((s.layer, cx, cy)).or_default().push((i, slot));
        }
    }
    let near = |layer: usize, p: Point| -> Vec<usize> {
        let (cx, cy) = cell(p);
        let mut out: Vec<usize> = vec![];
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(v) = index.get(&(layer, cx + dx, cy + dy)) else { continue };
                for &(i, _) in v {
                    if out.contains(&i) {
                        continue;
                    }
                    let s = &segs[i];
                    if s.a.distance(p) <= JOIN || s.b.distance(p) <= JOIN {
                        out.push(i);
                    }
                }
            }
        }
        out
    };
    let no_run = || format!("no unbranched track run joins tracks {} and {} on this net", segs[start].id.0, segs[end].id.0);
    let walk = |slot: u8| -> Result<Option<Vec<usize>>, String> {
        let mut path = vec![start];
        let mut seen = vec![false; segs.len()];
        seen[start] = true;
        let mut cur = start;
        let mut exit = slot;
        loop {
            let p = endpoint(&segs[cur], exit);
            let mut hits: Vec<usize> = vec![];
            for i in near(layer, p) {
                if i == cur {
                    continue;
                }
                match shared(&segs[cur], &segs[i]) {
                    Err(e) => return Err(e),
                    Ok(None) => {}
                    Ok(Some(_)) => hits.push(i),
                }
            }
            if hits.is_empty() {
                return Ok(None);
            }
            if hits.len() > 1 {
                let others: Vec<String> = hits.iter().map(|&i| segs[i].id.0.to_string()).collect();
                return Err(format!("ambiguous tuning run: track {} at {} meets tracks {} (a branch: no unbranched track run joins tracks {} and {}; tune one track at a time, or remove the branch)", segs[cur].id.0, at(p), others.join(", "), segs[start].id.0, segs[end].id.0));
            }
            let next = hits[0];
            if next == end {
                path.push(next);
                return Ok(Some(path));
            }
            if seen[next] {
                return Err(format!("ambiguous tuning run: tracks {} and {} close a cycle (no unbranched track run joins tracks {} and {}; tune one track at a time, or break the loop)", segs[cur].id.0, segs[next].id.0, segs[start].id.0, segs[end].id.0));
            }
            let Some((_, q)) = shared(&segs[cur], &segs[next])? else { return Ok(None) };
            exit = if segs[next].a.distance(q) <= JOIN { 1 } else { 0 };
            seen[next] = true;
            path.push(next);
            cur = next;
        }
    };
    match (walk(0), walk(1)) {
        (Err(e), _) | (_, Err(e)) => Err(e),
        (Ok(Some(_)), Ok(Some(_))) => Err(format!("ambiguous tuning run: more than one way joins tracks {} and {} (the run must be unbranched)", segs[start].id.0, segs[end].id.0)),
        (Ok(Some(p)), Ok(None)) | (Ok(None), Ok(Some(p))) => Ok(p),
        (Ok(None), Ok(None)) => Err(no_run()),
    }
}

/// Refuse anything but the two tracks at a joint: a pad, via, branch or other copper there is
/// ambiguous for one pattern across a bend. Tracks on other layers are unrelated to this run.
fn check_joint(board: &Board, ix: &Index, net: NetId, layer: usize, p: Point, a: &Seg, b: &Seg) -> Result<(), String> {
    let where_ = format!("the joint {} between tracks {} and {}", at(p), a.id.0, b.id.0);
    let probe = Shape::capsule(p, p, 0);
    for i in ix.near(layer, Rect::new(p, p).inflate(1_000)) {
        let o = &ix.obs[i];
        if o.info.is_none() || distance(&probe, &o.shape).0 > 1.0 {
            continue;
        }
        let Some(key) = &o.key else { continue };
        let name = coppercraft_drc::names::describe(board, key);
        if matches!(key, ItemRef::Pad { .. }) {
            return Err(format!("{name} is a pad at {where_}: a tuning pattern across a bend cannot have a pad at its joint (move the pad, or tune one track at a time)"));
        }
        if let Some(idx) = o.src {
            let it = &board.items[idx];
            if it.id == a.id || it.id == b.id {
                continue;
            }
            match &it.kind {
                Kind::Pad(_) => return Err(format!("{name} is a pad at {where_}: a tuning pattern across a bend cannot have a pad at its joint (move the pad, or tune one track at a time)")),
                Kind::Via(_) => return Err(format!("{name} is a via at {where_}: a tuning pattern across a bend cannot change layer at its joint (drop the via, or tune one track at a time)")),
                _ if it.net == Some(net) => return Err(format!("ambiguous tuning run at {where_}: {name} also meets there (the run must be unbranched: tune one track at a time, or remove it)")),
                _ => return Err(format!("ambiguous tuning run at {where_}: {name} touches the joint (the run must be clear: move it or tune one track at a time)")),
            }
        }
        if o.net == Some(net) {
            return Err(format!("ambiguous tuning run at {where_}: {name} also meets there (the run must be unbranched: tune one track at a time, or remove it)"));
        }
        return Err(format!("ambiguous tuning run at {where_}: {name} touches the joint (the run must be clear: move it or tune one track at a time)"));
    }
    Ok(())
}

/// One pattern across the run of tracks its `from` and `to` point to, when they are on different
/// tracks of an unbranched run. None means the usual single-track tuning, when both points are on
/// the clicked track.
pub fn tune_run(board: &mut Board, net: NetId, opts: &TuneOptions, form: &PatternOptions, how: (TargetFrom, TuningSize), mut fresh: &mut dyn FnMut() -> Id) -> Result<Option<RunTuned>, String> {
    let Some(al) = opts.along else { return Ok(None) };
    not_owned(board, opts)?;
    form.check()?;
    let ix = Index::new(board);
    let tracks = segs(board, &ix, net);
    let Some(clicked) = tracks.iter().position(|s| s.id == al.track) else { return Ok(None) };
    let on = |p: Point| -> Vec<usize> { tracks.iter().enumerate().filter(|(_, s)| dist_to(s, p) <= ON).map(|(i, _)| i).collect() };
    let (froms, tos) = (on(al.from), on(al.to));
    if froms.is_empty() || tos.is_empty() {
        return Ok(None);
    }
    if froms.iter().all(|&i| i == clicked) && tos.iter().all(|&i| i == clicked) {
        return Ok(None);
    }
    let pick = |ids: &[usize], which: &str, p: Point| -> Result<usize, String> {
        match ids {
            [one] => Ok(*one),
            _ => {
                let list: Vec<String> = ids.iter().map(|i| tracks[*i].id.0.to_string()).collect();
                Err(format!("ambiguous tuning run for track {}: the `{which}` point {} is on tracks {} at once; give a point on one track away from the joint", al.track.0, at(p), list.join(", ")))
            }
        }
    };
    let start = pick(&froms, "from", al.from)?;
    if start == clicked && tos.contains(&clicked) {
        return Ok(None);
    }
    let end = pick(&tos, "to", al.to)?;
    if start == end {
        return Ok(None);
    }
    let path = path_between(&tracks, start, end)?;
    if !path.contains(&clicked) {
        return Err(format!("ambiguous tuning run: item {} is not on the run joining tracks {} and {}", al.track.0, tracks[start].id.0, tracks[end].id.0));
    }
    let first = &tracks[path[0]];
    for &i in &path[1..] {
        let s = &tracks[i];
        if s.layer != first.layer {
            return Err(format!("the tuning run changes layer at track {}: tracks {} and {} are on different layers (a pattern stays on one layer: tune each layer separately)", s.id.0, first.id.0, s.id.0));
        }
        if s.width != first.width {
            return Err(format!("the tuning run changes width at track {}: tracks {} and {} have different widths (a pattern needs one width: tune each track separately)", s.id.0, first.id.0, s.id.0));
        }
    }
    let mut joints = vec![];
    for pair in path.windows(2) {
        let s = &tracks[pair[0]];
        let t = &tracks[pair[1]];
        match shared(s, t)? {
            Some((p, _)) => joints.push(p),
            None => return Err(format!("tracks {} and {} do not meet (no unbranched track run joins them)", s.id.0, t.id.0)),
        }
    }
    for (k, &p) in joints.iter().enumerate() {
        check_joint(board, &ix, net, first.layer, p, &tracks[path[k]], &tracks[path[k + 1]])?;
    }
    let mut base = vec![];
    for (k, &i) in path.iter().enumerate() {
        let s = &tracks[i];
        let a = if k == 0 { if s.a.distance(joints[0]) <= JOIN { s.b } else { s.a } } else { joints[k - 1] };
        let b = if k + 1 == path.len() { if s.a.distance(joints[k - 1]) <= JOIN { s.b } else { s.a } } else { joints[k] };
        base.push(Straight { a, b, width: s.width });
    }
    let name = board.net_name(net).unwrap_or("?").to_string();
    let mm = |c: Coord| format!("{:.3}mm", c as f64 / 1e6);
    let before = net_length(board, net);
    if before == 0 {
        return Err(format!("{name} has no tracks to tune (route it first)"));
    }
    let need = (opts.target - before) as f64;
    if need < 0.0 {
        return Err(format!("{name} is already {}, longer than the {} target (tuning only adds length: shorten the route, or tune the other net up to this one)", mm(before), mm(opts.target)));
    }
    if need < 1.0 {
        return Ok(None);
    }
    let settings = TuningSettings {
        size: how.1,
        style: opts.style.into(),
        corners: form.corners,
        amplitude: opts.amplitude.unwrap_or(opts.style.default_amplitude(first.width as f64).round() as Coord),
        space: opts.spacing.unwrap_or(3 * first.width),
        miter: form.miter,
        single_side: form.single_side,
        target: Some(opts.target),
        target_from: how.0,
        ..Default::default()
    };
    let replaced: Vec<Id> = path.iter().map(|&i| tracks[i].id).collect();
    let id = fresh();
    let was = board.clone();
    board.tunings.push(Tuning { id, origin: None, settings: settings.clone(), lanes: vec![Lane { base, members: replaced.clone() }] });
    let mut new_ids = vec![];
    let drawn = {
        let mut next = || {
            let id = fresh();
            new_ids.push(id);
            id
        };
        redraw(board, id, &Redraw { settings, run: Some((al.from, al.to)), side: al.side, reach: false }, &mut next)
    };
    let drawn = match drawn {
        Ok(r) => r,
        Err(e) => {
            *board = was;
            return Err(e);
        }
    };
    let after = drawn.nets.first().map_or(before, |n| n.2);
    Ok(Some(RunTuned { pattern: id, replaced, new_ids, before, after, target: opts.target, short: drawn.short, bumps: drawn.bumps }))
}
