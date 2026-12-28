//! KiCad's length tuning patterns. The tracks and arcs of one are ordinary copper, read as such;
//! here the pattern gets hold of them. Only what the copper bears out is believed: a pattern that
//! says something else than its tracks, or whose settings are of an unknown kind, stays plain
//! tracks.

use super::board::Cx;
use crate::import::{child_text, fp};
use crate::sexpr::Node;
use coppercraft_model::geom::{Coord, Point, mm};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, NetId};
use coppercraft_model::tuning::{Lane, Straight, Tuning, TuningCorners, TuningSettings, TuningSize, ends};
use coppercraft_model::Id;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Ends this close join, and a point this close to a line is on it: an arc is kept by its centre,
/// radius and angles, so its ends are not the file's to the last nanometre.
const NEAR: f64 = 1_000.0;
/// How much higher than the settings say a bump may be: KiCad rounds where it draws them.
const HIGHER: f64 = 10_000.0;
/// The length KiCad writes for a target that is not set.
const UNSET: Coord = 1_000_000 * 1_000_000;

/// A track or arc with its ends.
struct Piece {
    id: Id,
    a: Point,
    b: Point,
    track: bool,
}

/// A piece by its place in a list, with the end it is entered and left by.
type Step = (usize, Point, Point);

/// The copper of one net of a pattern, end to end.
struct Chain {
    net: NetId,
    width: Coord,
    ids: Vec<Id>,
    /// Its first and last piece, the free end first; an arc is only its end.
    tips: [[Point; 2]; 2],
    /// All the corners and tops of its bumps.
    points: Vec<Point>,
}

/// How far `p` is from the line through `line`, and how far along it the nearest place is.
fn beside(line: &[Point], p: Point) -> (f64, f64) {
    let (mut best, mut before) = ((f64::MAX, 0.0), 0.0);
    for w in line.windows(2) {
        let l = w[0].distance(w[1]);
        let d = ((w[1].x - w[0].x) as f64 / l, (w[1].y - w[0].y) as f64 / l);
        let (x, y) = ((p.x - w[0].x) as f64, (p.y - w[0].y) as f64);
        let t = (x * d.0 + y * d.1).clamp(0.0, l);
        let off = (x - t * d.0).hypot(y - t * d.1);
        if off < best.0 {
            best = (off, before + t);
        }
        before += l;
    }
    best
}

/// Put the tracks and arcs `items` of one net one after another; none when they branch, leave a
/// gap or differ in width.
fn chain(items: &[&Item]) -> Option<Chain> {
    let net = items.first()?.net?;
    let mut pieces = vec![];
    let (mut points, mut widths) = (vec![], BTreeSet::new());
    for i in items {
        let (a, b) = ends(&i.kind)?;
        points.extend([a, b]);
        let (Kind::Track { width, .. } | Kind::Arc { width, .. }) = &i.kind else { return None };
        widths.insert(*width);
        if let Kind::Arc { arc, .. } = &i.kind {
            points.push(arc.mid_point());
        }
        pieces.push(Piece { id: i.id, a, b, track: matches!(i.kind, Kind::Track { .. }) });
    }
    if widths.len() != 1 {
        return None;
    }
    // From the free end that leaves the smallest gaps: a piece may be shorter than what is near.
    let walks = pieces.iter().flat_map(|p| [p.a, p.b]).filter_map(|start| walk(&pieces, start));
    let (_, way) = walks.min_by(|a, b| a.0.total_cmp(&b.0))?;
    let tip = |k: usize, free: Point, other: Point| [free, if pieces[k].track { other } else { free }];
    let (first, last) = (way.first()?, way.last()?);
    let tips = [tip(first.0, first.1, first.2), tip(last.0, last.2, last.1)];
    Some(Chain { net, width: *widths.first()?, ids: way.iter().map(|w| pieces[w.0].id).collect(), tips, points })
}

/// All `pieces` one after another from `start`: the sum of the gaps, and the way.
fn walk(pieces: &[Piece], start: Point) -> Option<(f64, Vec<Step>)> {
    let (mut at, mut gaps, mut way) = (start, 0.0, vec![]);
    let mut open: Vec<usize> = (0..pieces.len()).collect();
    while !open.is_empty() {
        let next = open.iter().enumerate().flat_map(|(n, k)| [(n, pieces[*k].a, pieces[*k].b), (n, pieces[*k].b, pieces[*k].a)]);
        let (n, a, b) = next.min_by(|x, y| x.1.distance(at).total_cmp(&y.1.distance(at)))?;
        if a.distance(at) > NEAR {
            return None;
        }
        gaps += a.distance(at);
        way.push((open.remove(n), a, b));
        at = b;
    }
    Some((gaps, way))
}

/// The points listed in `n`.
fn points(n: &Node) -> Vec<Point> {
    n.find_all("xy").filter_map(|p| Some(fp((p.arg(0)?.parse().ok()?, p.arg(1)?.parse().ok()?)))).collect()
}

/// The points of base line `name`.
fn base(n: &Node, name: &str) -> Vec<Point> {
    let mut v = n.find(name).and_then(|b| b.find("pts")).map_or(vec![], points);
    v.dedup();
    v
}

/// The part of `line` that `c` took the place of, from one end of it to the other; its copper is
/// turned to run the way the line does. KiCad joins the last track to the straight one after the
/// pattern, so `line` goes on to the end of that.
fn replaced(line: &mut Vec<Point>, c: &mut Chain) -> Option<Vec<Straight>> {
    for tip in c.tips {
        let on = |p: Point| beside(&tip, p).0 <= NEAR;
        if beside(line, tip[0]).0 <= NEAR {
            continue;
        } else if on(*line.last()?) {
            line.push(tip[0]);
        } else if on(line[0]) {
            line.insert(0, tip[0]);
        } else {
            return None;
        }
    }
    let [mut a, mut b] = c.tips.map(|t| beside(line, t[0]).1);
    if a > b {
        c.tips.reverse();
        c.ids.reverse();
        (a, b) = (b, a);
    }
    if b - a < NEAR {
        return None;
    }
    let mut points = vec![c.tips[0][0]];
    points.extend(line.iter().copied().filter(|p| (a + NEAR..b - NEAR).contains(&beside(line, *p).1)));
    points.push(c.tips[1][0]);
    // A point the line goes straight on at is no bend.
    while let Some(k) = points.windows(3).position(|w| beside(&[w[0], w[2]], w[1]).0 <= NEAR) {
        points.remove(k + 1);
    }
    Some(points.windows(2).map(|w| Straight { a: w[0], b: w[1], width: c.width }).collect())
}

/// The setting `name`, a length. One of over 10 m is damaged.
fn length(n: &Node, name: &str) -> Option<Coord> {
    child_text(n, name)?.parse::<f64>().ok().filter(|v| v.abs() <= 10_000.0).map(mm)
}

/// The target length and how near is near enough, when the pattern itself gives them.
fn target(n: &Node) -> Option<(Coord, Coord)> {
    let set = |name: &str| length(n, name).filter(|v| *v > 0 && *v < UNSET);
    let t = set("target_length")?;
    let off = [set("target_length_min").map(|v| t - v), set("target_length_max").map(|v| v - t)];
    Some((t, off.into_iter().flatten().min().unwrap_or(0).max(0)))
}

/// The settings of pattern `n` for bumps on tracks `width` wide, with a pair's `pitch` (0 for one
/// net). KiCad's amplitude is of the middle of a pair's outer track over the middle of the pair, so
/// each track of it stands half the pitch more out of its own straight run.
fn settings(n: &Node, width: Coord, pitch: Coord) -> Option<TuningSettings> {
    let yes = |name: &str| match child_text(n, name) {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    };
    let percent = child_text(n, "corner_radius_percent")?.parse::<f64>().ok().filter(|p| (0.0..=100.0).contains(p))?;
    let (target, tolerance) = target(n).map_or((None, 0), |(t, near)| (Some(t), near));
    let amplitude = length(n, "max_amplitude").filter(|a| *a > 0)? + pitch / 2;
    // KiCad gives the distance between the middles of the legs.
    let space = length(n, "min_spacing")? - width - pitch;
    // A radius of 100 percent is half the distance between legs.
    let corners = if yes("rounded")? { TuningCorners::MiteredArcs } else { TuningCorners::MiteredLines };
    let single_side = yes("single_sided")? || child_text(n, "tuning_mode") == Some("diff_pair_skew");
    // Its copper stays as it was drawn.
    (space > 0).then(|| TuningSettings { size: TuningSize::Manual, corners, amplitude, space, miter: percent / 100.0 * TuningCorners::MOST, single_side, target, tolerance, ..Default::default() })
}

/// Pattern `n` with the copper it says is its own. `items` are the board's by KiCad's uuid.
fn read(b: &Board, n: &Node, items: &HashMap<&str, Vec<&Item>>) -> Option<Tuning> {
    let nets = match (child_text(n, "type")?, child_text(n, "tuning_mode")?) {
        ("tuning_pattern", "single" | "diff_pair_skew") => 1,
        ("tuning_pattern", "diff_pair") => 2,
        _ => return None,
    };
    let Some(Node::List(members)) = n.find("members") else { return None };
    let (mut by_net, mut layers): (Vec<Vec<&Item>>, HashSet<Layer>) = (vec![], HashSet::new());
    for m in members.iter().skip(1) {
        let [i] = items.get(m.text()?)?[..] else { return None };
        let (Kind::Track { layer, .. } | Kind::Arc { layer, .. }) = i.kind else { return None };
        layers.insert(layer);
        match by_net.iter_mut().find(|v| v[0].net == i.net) {
            Some(v) => v.push(i),
            None => by_net.push(vec![i]),
        }
    }
    if by_net.len() != nets || layers.len() != 1 || !layers.iter().all(|l| l.is_copper()) {
        return None;
    }
    let mut lines: Vec<Vec<Point>> = ["base_line", "base_line_coupled"].map(|k| base(n, k)).into_iter().filter(|l| l.len() > 1).collect();
    // The line it was drawn along starts and ends where the pattern does.
    let first = lines.first()?;
    let at = |name: &str| points(n.find(name)?).first().copied();
    if first[0].distance(at("origin")?) > NEAR || first.last()?.distance(at("end")?) > NEAR {
        return None;
    }
    let pitch = match &lines[..] {
        [a, b] if nets == 2 => beside(a, b[0]).0.max(beside(b, a[0]).0).round() as Coord,
        _ if nets == 2 => return None,
        _ => 0,
    };
    let (mut lanes, mut on, mut set) = (vec![], None, None);
    for v in by_net {
        let mut c = chain(&v)?;
        let off = |l: &[Point]| beside(l, c.tips[0][0]).0.min(beside(l, c.tips[1][0]).0);
        let k = (0..lines.len()).min_by(|i, j| off(&lines[*i]).total_cmp(&off(&lines[*j])))?;
        let mut line = lines.swap_remove(k);
        let base = replaced(&mut line, &mut c)?;
        let s = settings(n, c.width, pitch)?;
        if c.points.iter().any(|p| beside(&line, *p).0 > s.amplitude as f64 + HIGHER) || *set.get_or_insert(s.clone()) != s {
            return None;
        }
        on = on.max(Some(coppercraft_drc::net_length(b, c.net)));
        lanes.push(Lane { base, members: c.ids });
    }
    let mut settings = set?;
    // The file says whether the target was reached. One KiCad works out itself (from its rules or
    // the other net of a pair) is not in the file, and one that is may be for a part of a net with
    // branches; where that does not agree with the length of the net here, that length is the target.
    let long = on?;
    let agrees = match (child_text(n, "last_status"), settings.target) {
        (Some("tuned"), t) => t.is_some_and(|t| (long - t).abs() <= settings.tolerance.max(NEAR as Coord)),
        (Some("too_short"), Some(t)) => long < t,
        _ => true,
    };
    if !agrees {
        settings.target = on;
    }
    Some(Tuning { id: Id::default(), origin: None, settings, lanes })
}

impl Cx<'_> {
    /// The board's tuning patterns. One that cannot be read is noted, and stays plain tracks.
    pub fn tunings(&mut self, root: &Node, b: &Board) -> Vec<Tuning> {
        let mut items: HashMap<&str, Vec<&Item>> = HashMap::new();
        for i in &b.items {
            if let Some(o) = i.origin.as_ref().filter(|o| !o.stream.is_empty()) {
                items.entry(&o.stream).or_default().push(i);
            }
        }
        let mut out: Vec<Tuning> = vec![];
        let mut owned = HashSet::new();
        for n in root.find_all("generated") {
            let found = read(b, n, &items).filter(|t| t.members().all(|m| !owned.contains(&m)));
            let Some(mut t) = found else {
                self.notes.note("a tuning pattern is plain tracks here", child_text(n, "last_netname").unwrap_or(""));
                continue;
            };
            owned.extend(t.members());
            t.id = self.project.new_id();
            t.origin = Some(self.origin(child_text(n, "uuid").unwrap_or("")));
            out.push(t);
        }
        out
    }
}
