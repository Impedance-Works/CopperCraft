//! Differential pairs and matched lengths: the widths of a pair's tracks, the gap where its two
//! nets run side by side and how far they run apart (DiffPairsRouting), and nets that must be the
//! same length within a tolerance (MatchedLengths, by [`net_length`]). A pair's own checks look
//! only at its free tracks and arcs.

use super::*;
use crate::routing::on_layer;
use coppercraft_model::pairs::scoped_pairs;
use coppercraft_rules::values::MatchedLengths;
use rayon::prelude::*;

/// The routed nets one MatchedLengths rule holds to the same length.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LengthGroup {
    pub rule: String,
    /// A "within each pair" rule's pair: its group is that pair's two nets.
    pub pair: Option<String>,
    /// The rule compares the time a signal takes, not the length.
    pub by_delay: bool,
    pub nets: Vec<GroupNet>,
}

/// A net under a MatchedLengths rule.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GroupNet {
    pub net: NetId,
    /// Its length ([`net_length`]).
    pub length: Coord,
    /// The length that matches it to the longest net of the group, or to the slowest under a rule
    /// in delay units. The error says why a delay is not known.
    pub target: Result<Coord, String>,
    /// How far below `target` the rule lets it be.
    pub tolerance: Option<Coord>,
}

impl LengthGroup {
    pub fn net(&self, net: NetId) -> Option<&GroupNet> {
        self.nets.iter().find(|n| n.net == net)
    }
}

/// Every enabled MatchedLengths rule with the routed nets it covers (a net counts under the
/// first rule by priority that matches it, as in DRC). A "within each pair" rule gives one group
/// per pair; a net may be under one of those and one group rule at once, and both are checked.
/// Group rules come first.
pub fn length_groups(board: &Board) -> Vec<LengthGroup> {
    let rules: Vec<Rule> = effective_rules(board);
    if of_kind(&rules, &RuleKind::MatchedLengths).is_empty() {
        return vec![];
    }
    let cx = Ctx::flatten(board, &rules);
    let items = length::NetItems::of(board);
    let pairs = scoped_pairs(board);
    let mut out = cx
        .length_groups(board, &pairs, &items)
        .into_iter()
        .map(|(rule, pair, list)| {
            let m = matched(rule);
            let by_delay = m.use_delay == Some(true);
            let longest = list.iter().map(|e| e.1).fold(0.0, f64::max);
            let nets = if by_delay {
                let ps = length::delays_with(board, list.iter().map(|e| e.0), &cx.copper, &items);
                let slowest = ps.iter().flatten().map(|d| d.ps).fold(0.0, f64::max);
                list.iter().enumerate().map(|(i, e)| {
                    let nm_per_ps = ps.as_ref().map_or(0.0, |p| p[i].nm_per_ps());
                    GroupNet {
                        net: e.0,
                        length: e.1.round() as Coord,
                        target: ps.as_ref().map(|p| (e.1 + (slowest - p[i].ps) * nm_per_ps).round() as Coord).map_err(Clone::clone),
                        tolerance: m.delay_tolerance.filter(|_| nm_per_ps > 0.0).map(|t| (t * nm_per_ps).round() as Coord),
                    }
                }).collect()
            } else {
                list.iter().map(|e| GroupNet { net: e.0, length: e.1.round() as Coord, target: Ok(longest.round() as Coord), tolerance: m.tolerance.map(|t| t.0) }).collect()
            };
            LengthGroup { rule: rule.name().to_string(), pair: pair.map(str::to_string), by_delay, nets }
        })
        .collect::<Vec<_>>();
    // Group rules first: a net's length target is its group's longest, not its partner's.
    out.sort_by_key(|g| g.pair.is_some());
    out
}

/// MatchedLengths rules DRC could not check: a scope CopperCraft cannot evaluate (which nets it
/// covers is then unknown), or a rule in delay units whose stack does not say how fast signals
/// travel (its nets are known). Reason and what to do next for each.
pub fn unchecked_lengths(board: &Board) -> Vec<UncheckedRule> {
    let mut out: Vec<UncheckedRule> = scopes::unchecked_rules(board).into_iter().filter(|u| u.kind == RuleKind::MatchedLengths).collect();
    let rules = effective_rules(board);
    let timed: Vec<&str> = rules
        .iter()
        .filter(|r| {
            let m = matched(r);
            r.kind() == RuleKind::MatchedLengths && r.enabled() && !silent(r) && m.use_delay == Some(true) && m.delay_tolerance.is_some()
        })
        .map(Rule::name)
        .collect();
    if !timed.is_empty() {
        for g in length_groups(board).into_iter().filter(|g| g.by_delay && timed.contains(&g.rule.as_str())) {
            let Some(e) = g.nets.iter().find_map(|n| n.target.as_ref().err().cloned()) else { continue };
            let reason = format!("the tolerance is a time, and how fast signals travel on this board is not known, so these nets are not checked: {e}");
            match out.iter_mut().find(|u| u.kind == RuleKind::MatchedLengths && u.rule == g.rule && u.reason == reason) {
                Some(u) => {
                    let nets = u.nets.get_or_insert_default();
                    for n in &g.nets {
                        if !nets.contains(&n.net) {
                            nets.push(n.net);
                        }
                    }
                }
                None => out.push(UncheckedRule { kind: RuleKind::MatchedLengths, rule: g.rule.clone(), reason, fix: String::new(), nets: Some(g.nets.iter().map(|n| n.net).collect()) }),
            }
        }
    }
    out
}

/// Whether a MatchedLengths rule checks each differential pair's two nets against each other.
pub fn within_pair(rule: &Rule) -> bool {
    matched(rule).within_pair == Some(true)
}

/// A MatchedLengths rule's values; none of them set for another kind of rule.
fn matched(rule: &Rule) -> MatchedLengths {
    match rule.values() {
        RuleValues::MatchedLengths(m) => m,
        _ => MatchedLengths::default(),
    }
}

/// What the rules see of a track in a pair: the track, plus the pair's name.
struct InPair<'a> {
    info: &'a Info,
    pair: Option<&'a str>,
}

impl ObjectInfo for InPair<'_> {
    fn kind(&self) -> ObjectKind {
        self.info.kind()
    }
    fn net(&self) -> Option<&str> {
        self.info.net()
    }
    fn net_classes(&self) -> &[String] {
        self.info.net_classes()
    }
    fn component(&self) -> Option<&str> {
        self.info.component()
    }
    fn net_on_board(&self) -> Option<&str> {
        self.info.net_on_board()
    }
    fn component_on_board(&self) -> Option<&str> {
        self.info.component_on_board()
    }
    fn component_classes(&self) -> &[String] {
        self.info.component_classes()
    }
    fn layer(&self) -> Option<&str> {
        self.info.layer()
    }
    fn diff_pair_classes(&self) -> &[String] {
        self.info.diff_pair_classes()
    }
    fn diff_pair(&self) -> Option<&str> {
        self.pair
    }
}

/// Where two straight tracks (from, to and length) run side by side: how far apart their middles are,
/// and from where to where along the first. None when they are not parallel or not beside each other.
/// The gap a pair's rule asks for is measured there and nowhere else.
pub fn side_by_side((a, b, len): (Point, Point, f64), (c, d, other): (Point, Point, f64)) -> Option<(f64, f64, f64)> {
    if len <= 0.0 || other <= 0.0 {
        return None;
    }
    let (ux, uy) = ((b.x - a.x) as f64 / len, (b.y - a.y) as f64 / len);
    let (vx, vy) = ((d.x - c.x) as f64 / other, (d.y - c.y) as f64 / other);
    if (ux * vy - uy * vx).abs() > 0.02 {
        return None;
    }
    let (dx, dy) = ((c.x - a.x) as f64, (c.y - a.y) as f64);
    let p0 = ux * dx + uy * dy;
    let p1 = ux * (d.x - a.x) as f64 + uy * (d.y - a.y) as f64;
    let (lo, hi) = (p0.min(p1).max(0.0), p0.max(p1).min(len));
    (hi > lo).then(|| ((ux * dy - uy * dx).abs(), lo, hi))
}

/// One track or arc of a net.
struct Run {
    id: Id,
    layer: Layer,
    a: Point,
    b: Point,
    arc: Option<coppercraft_geom::Arc>,
    width: Coord,
    len: f64,
}

impl Run {
    fn mid(&self) -> Point {
        match &self.arc {
            Some(c) => {
                let t = (c.start + c.sweep / 2.0).to_radians();
                pt(c.centre.x + (c.radius as f64 * t.cos()).round() as Coord, c.centre.y + (c.radius as f64 * t.sin()).round() as Coord)
            }
            None => pt((self.a.x + self.b.x) / 2, (self.a.y + self.b.y) / 2),
        }
    }

    fn ends(&self) -> (Point, Point) {
        match &self.arc {
            Some(a) => (a.start_point(), a.end_point()),
            None => (self.a, self.b),
        }
    }

    /// The stretches of this run beside `others` at an edge-to-edge gap of at most `max_gap`,
    /// along the run from its start, and the smallest such gap with where it is.
    fn coupled_spans(&self, others: &[Run], max_gap: f64) -> (Vec<(f64, f64)>, Option<(f64, Point, Id)>) {
        let mut spans: Vec<(f64, f64)> = vec![];
        let mut least: Option<(f64, Point, Id)> = None;
        for t in others.iter().filter(|t| t.layer == self.layer) {
            let half = (self.width + t.width) as f64 / 2.0;
            match (&self.arc, &t.arc) {
                (None, None) if self.len > 0.0 && t.len > 0.0 => {
                    let Some((off, lo, hi)) = side_by_side((self.a, self.b, self.len), (t.a, t.b, t.len)) else { continue };
                    let gap = off - half;
                    if gap > max_gap + SLACK {
                        continue;
                    }
                    spans.push((lo, hi));
                    let m = (lo + hi) / 2.0;
                    let along = |a: Coord, b: Coord| a + ((b - a) as f64 / self.len * m).round() as Coord;
                    let at = pt(along(self.a.x, self.b.x), along(self.a.y, self.b.y));
                    if least.is_none_or(|(g, _, _)| gap < g) {
                        least = Some((gap, at, t.id));
                    }
                }
                (Some(s), Some(o)) => {
                    let (dx, dy) = ((o.centre.x - s.centre.x) as f64, (o.centre.y - s.centre.y) as f64);
                    if dx.hypot(dy) > SLACK {
                        continue;
                    }
                    let gap = (s.radius - o.radius).abs() as f64 - half;
                    if gap > max_gap + SLACK {
                        continue;
                    }
                    let (s0, s1) = (s.start.min(s.start + s.sweep), s.start.max(s.start + s.sweep));
                    let (o0, o1) = (o.start.min(o.start + o.sweep), o.start.max(o.start + o.sweep));
                    for k in [-360.0, 0.0, 360.0] {
                        let (lo, hi) = (s0.max(o0 + k), s1.min(o1 + k));
                        if hi > lo {
                            let r = s.radius as f64;
                            let (lo, hi) = if s.sweep >= 0.0 {
                                ((lo - s.start).to_radians() * r, (hi - s.start).to_radians() * r)
                            } else {
                                ((s.start - hi).to_radians() * r, (s.start - lo).to_radians() * r)
                            };
                            spans.push((lo, hi));
                            if least.is_none_or(|(g, _, _)| gap < g) {
                                least = Some((gap, self.mid(), t.id));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f64, f64)> = vec![];
        for (lo, hi) in spans {
            if let Some(last) = merged.last_mut() && lo <= last.1 {
                last.1 = last.1.max(hi);
            } else if hi > lo {
                merged.push((lo, hi));
            }
        }
        (merged, least)
    }
}

/// A pad at one end of a pair: where it is, how far its copper reaches and what that copper is.
#[derive(Debug, Clone)]
pub struct PairPad {
    pub at: Point,
    pub reach: f64,
    /// The pad's copper on each layer it is on, and how far it reaches there; no layer is every layer.
    copper: Vec<(Option<Layer>, Geo, f64)>,
}

impl PairPad {
    fn on(&self, layer: Layer) -> Option<(&Geo, f64)> {
        self.copper.iter().find(|(l, _, _)| l.is_none_or(|l| l == layer)).map(|(_, geo, reach)| (geo, *reach))
    }
}

fn half_size(size: Point) -> f64 {
    size.x.max(size.y) as f64 / 2.0
}

/// Ends this close are drawn to meet a lead-in, as lengths count them.
const LEAD_MEET: f64 = 5_000.0;
/// The most a lead-in leaves out: a pad whose partner is further off (a test point on one side)
/// is not the end of a fan-in.
const LEAD_MOST: f64 = 5_000_000.0;

fn pair_pad(p: &Pad, at: Point, copper: Vec<(Option<Layer>, Geo, f64)>) -> PairPad {
    PairPad { at, reach: half_size(p.size), copper }
}

/// A pad that is not part of a footprint: its shape on its own layer, or on all of them.
fn free_pad(p: &Pad) -> PairPad {
    let through = p.layer == Layer::MultiLayer || p.hole.as_ref().is_some_and(|h| h.plated);
    let geo = pad_geo(p.at, p.angle, p.shape, p.size);
    let reach = half_size(p.size);
    pair_pad(p, p.at, geo.map(|g| ((!through).then_some(p.layer), g, reach)).into_iter().collect())
}

fn item_pads(items: &[coppercraft_model::Shared<Item>]) -> Vec<PairPad> {
    items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) => Some(free_pad(p)),
        _ => None,
    }).collect()
}

/// Every pad of `net`, free or part of a footprint, where it lands.
pub fn net_pads(board: &Board, net: NetId) -> Vec<PairPad> {
    let (copper, removed) = (Copper::of(board), Removed::of(board));
    // The pad's copper on each layer: its shape there, or the plated hole where it has none.
    let lands = |item: &Item, p: &Pad, part: Option<Id>, place: Place| {
        let (at, angle, gone) = (place.p(p.at), place.angle(p.angle), removed.pad(item.id, part, &p.name));
        let shapes = copper.pad(p, place).filter_map(|on| {
            if copper.has_pad(p, &on, gone) {
                Some((Some(copper.0[on.at]), pad_geo(at, angle, on.shape, on.size)?, half_size(on.size)))
            } else {
                let h = p.hole.as_ref().filter(|h| h.plated)?;
                let length = h.slot.map_or(h.diameter, |s| s.max(h.diameter));
                Some((Some(copper.0[on.at]), hole_geo(at, angle, h), length as f64 / 2.0))
            }
        });
        pair_pad(p, at, shapes.collect())
    };
    let mut out: Vec<PairPad> = board.items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) if p.net.or(i.net) == Some(net) => Some(lands(i, p, None, Place::FREE)),
        _ => None,
    }).collect();
    for c in &board.components {
        let place = Place::of(c);
        for i in &c.footprint.items {
            if let pcb::Kind::Pad(p) = &i.kind && p.net.or(i.net) == Some(net) {
                out.push(lands(i, p, Some(c.id), place));
            }
        }
    }
    out
}

/// How much of each of a pair's two tracks (positive, negative) runs further from the other than
/// `max_gap` gives for the layer, nm: what the uncoupled length limit counts. The unavoidable
/// fan-in from a pad to where the two sides first run together is left out. Layers without a gap
/// are left out.
pub fn pair_apart(pos: &[coppercraft_model::Shared<Item>], neg: &[coppercraft_model::Shared<Item>], max_gap: &dyn Fn(Layer) -> Option<Coord>) -> [Coord; 2] {
    let (pp, pn) = (item_pads(pos), item_pads(neg));
    pair_apart_with_pads(pos, neg, &pp, &pn, max_gap)
}

/// [`pair_apart`] with the pads of each side supplied, including pads of parts.
pub fn pair_apart_with_pads(pos: &[coppercraft_model::Shared<Item>], neg: &[coppercraft_model::Shared<Item>], pos_pads: &[PairPad], neg_pads: &[PairPad], max_gap: &dyn Fn(Layer) -> Option<Coord>) -> [Coord; 2] {
    let (p, n) = (item_runs(pos.iter().map(|i| &**i)), item_runs(neg.iter().map(|i| &**i)));
    [(&p, &n, pos_pads, neg_pads), (&n, &p, neg_pads, pos_pads)].map(|(mine, other, mine_pads, other_pads)| {
        apart_runs(mine, other, mine_pads, other_pads, max_gap).into_iter().sum::<f64>().round() as Coord
    })
}

/// The uncoupled length of each run after leaving out the lead-in from pads. A run's lead-in is
/// the uncoupled part from a pad to the first point the two sides run coupled, counted at most
/// as far as the pad separation needs.
fn apart_runs(mine: &[Run], other: &[Run], mine_pads: &[PairPad], other_pads: &[PairPad], max_gap: &dyn Fn(Layer) -> Option<Coord>) -> Vec<f64> {
    let spans: Vec<Option<Vec<(f64, f64)>>> = mine.iter().map(|r| max_gap(r.layer).map(|g| r.coupled_spans(other, g as f64).0)).collect();
    let lead = lead_in(mine, &spans, mine_pads, other_pads, &|layer| max_gap(layer).map(|g| g as f64));
    mine.iter().enumerate().map(|(i, r)| match &spans[i] {
        None => 0.0,
        Some(sp) => (r.len - sp.iter().map(|(lo, hi)| hi - lo).sum::<f64>()).max(0.0) - lead[i],
    }).collect()
}

/// The lead-in length of each run from pads of the pair, capped by the pad separation.
fn lead_in(runs: &[Run], spans: &[Option<Vec<(f64, f64)>>], pads: &[PairPad], other_pads: &[PairPad], max_gap: &dyn Fn(Layer) -> Option<f64>) -> Vec<f64> {
    let ends: Vec<(Point, Point)> = runs.iter().map(Run::ends).collect();
    let mut intervals: Vec<Vec<(f64, f64)>> = vec![vec![]; runs.len()];
    for pad in pads {
        for (i, r) in runs.iter().enumerate() {
            if spans[i].is_none() {
                continue;
            }
            let Some((geo, reach)) = pad.on(r.layer) else { continue };
            let Some(sep) = other_pads.iter().filter(|o| o.on(r.layer).is_some()).map(|o| pad.at.distance(o.at)).filter(|d| *d > 0.0).min_by(|a, b| a.total_cmp(b)) else { continue };
            let pitch = r.width as f64 + max_gap(r.layer).unwrap_or(0.0);
            let bound = if sep > pitch { sep.min(LEAD_MOST) } else { 0.0 };
            let mut starts = vec![];
            if ends[i].0.distance(pad.at) <= reach + SLACK && geo.reaches(ends[i].0) {
                starts.push(true);
            }
            if ends[i].1.distance(pad.at) <= reach + SLACK && geo.reaches(ends[i].1) {
                starts.push(false);
            }
            for forward in starts {
                walk_lead(runs, spans, &ends, pads, i, forward, bound, &mut intervals);
            }
        }
    }
    intervals.into_iter().enumerate().map(|(i, mut iv)| {
        iv.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut total, mut end) = (0.0, f64::MIN);
        for (lo, hi) in iv {
            let lo = lo.max(end);
            if hi > lo {
                total += hi - lo;
                end = hi;
            }
        }
        total.min(runs[i].len)
    }).collect()
}

/// Follow the uncoupled copper from a pad, on one layer, until the sides run coupled. Only a path
/// that gets there is a lead-in; its first `bound` is left out. The path goes on where two track
/// ends meet, or both lie on one of the net's `pads`, and what it crosses there counts towards
/// `bound`.
fn walk_lead(runs: &[Run], spans: &[Option<Vec<(f64, f64)>>], ends: &[(Point, Point)], pads: &[PairPad], start: usize, forward: bool, bound: f64, intervals: &mut [Vec<(f64, f64)>]) {
    let mut seen = HashSet::from([(start, forward)]);
    // Each run reached: which way it is walked, how far from the pad it starts, and the one before.
    let mut reached = vec![(start, forward, 0.0, None::<usize>)];
    let mut next = 0;
    while let Some(&(i, forward, used, _)) = reached.get(next) {
        let at = next;
        next += 1;
        let r = &runs[i];
        let Some(sp) = spans[i].as_deref() else { continue };
        if !sp.is_empty() {
            let mut back = Some(at);
            while let Some(k) = back {
                let (j, forward, used, before) = reached[k];
                let (r, sp) = (&runs[j], spans[j].as_deref().unwrap_or_default());
                let prefix = if forward {
                    sp.first().map_or(r.len, |s| s.0.min(r.len))
                } else {
                    sp.last().map_or(r.len, |s| (r.len - s.1).max(0.0))
                };
                let take = prefix.min(bound - used);
                if take > 0.0 {
                    intervals[j].push(if forward { (0.0, take) } else { (r.len - take, r.len) });
                }
                back = before;
            }
            continue;
        }
        let exit = if forward { ends[i].1 } else { ends[i].0 };
        for (j, o) in runs.iter().enumerate() {
            if j == i || o.layer != r.layer {
                continue;
            }
            for (end, way) in [(ends[j].0, true), (ends[j].1, false)] {
                let across = end.distance(exit);
                let joined = across <= LEAD_MEET || pads.iter().any(|p| p.on(r.layer).is_some_and(|(g, _)| g.reaches(exit) && g.reaches(end)));
                if joined && seen.insert((j, way)) {
                    reached.push((j, way, used + r.len + across, Some(at)));
                }
            }
        }
    }
}

fn runs(items: &length::NetItems, net: NetId) -> Vec<Run> {
    item_runs(items.pieces(net).iter().copied())
}

fn item_runs<'a>(items: impl Iterator<Item = &'a Item>) -> Vec<Run> {
    items
        .filter_map(|i| match &i.kind {
            pcb::Kind::Track { layer, a, b, width } => Some(Run { id: i.id, layer: *layer, a: *a, b: *b, arc: None, width: *width, len: ((b.x - a.x) as f64).hypot((b.y - a.y) as f64) }),
            pcb::Kind::Arc { layer, arc, width } => Some(Run { id: i.id, layer: *layer, a: arc.centre, b: arc.centre, arc: Some(*arc), width: *width, len: arc.radius as f64 * arc.sweep.abs().to_radians() }),
            _ => None,
        })
        .collect()
}

fn mm3(v: f64) -> String {
    format!("{:.3} mm", v / 1e6)
}

impl<'a> Ctx<'a> {
    pub(crate) fn hispeed(&mut self, board: &Board) {
        let diff = !of_kind(self.rules, &RuleKind::DiffPairsRouting).is_empty();
        let matched = !of_kind(self.rules, &RuleKind::MatchedLengths).is_empty();
        let lengths = !of_kind(self.rules, &RuleKind::Length).is_empty();
        if !(diff || matched || lengths) {
            return;
        }
        let items = length::NetItems::of(board);
        if diff {
            // Altium: a pair's widths are for its Differential Pairs Routing rule, "and not" for a
            // Width rule. A track that rule gives no width keeps the Width rule's verdict. On a
            // board that defines its pairs, nets only named like one are no pair here.
            let mut judged = HashSet::new();
            for p in &scoped_pairs(board) {
                self.diff_pair(board, p, &mut judged, &items);
            }
            self.out.retain(|v| v.kind != Kind::Width || !matches!(v.items[..], [ItemRef::Item(id)] if judged.contains(&id)));
        }
        if matched {
            self.matched_lengths(board, &scoped_pairs(board), &items);
        }
        if lengths {
            self.net_lengths(board, &items);
        }
    }

    /// Each routed net's length against its Length rule's MINLIMIT and MAXLIMIT,
    /// measured as MatchedLengths does. A net with nothing routed has no length to judge.
    fn net_lengths(&mut self, board: &Board, items: &length::NetItems) {
        for n in 0..board.nets.len() {
            let net = NetId(n as u32);
            let rs = runs(items, net);
            let Some(longest) = rs.iter().max_by(|a, b| a.len.total_cmp(&b.len)) else { continue };
            let info = self.run_info(board, longest);
            let Some(rule) = applicable(self.rules, &RuleKind::Length, &info, None) else { continue };
            let len = length::length_of_with(board, net, &self.copper, items);
            // unverified key: no corpus sample
            let (min, max) = (rule.length("MINLIMIT").map(|l| l.0 as f64), rule.length("MAXLIMIT").map(|l| l.0 as f64));
            let name = board.net_name(net).unwrap_or("?");
            let msg = match (min, max) {
                (Some(lo), _) if lo > 0.0 && len + SLACK < lo => Some(format!("net {name} is {} long, {} under the {} minimum; lengthen it", mm3(len), mm3(lo - len), mm3(lo))),
                (_, Some(hi)) if hi > 0.0 && len > hi + SLACK => Some(format!("net {name} is {} long, {} over the {} maximum; shorten it", mm3(len), mm3(len - hi), mm3(hi))),
                _ => None,
            };
            if let Some(m) = msg {
                self.out.push(Violation { kind: Kind::NetLength, message: format!("{}: {m}", label(rule, "")), at: longest.mid(), items: vec![ItemRef::Item(longest.id)] });
            }
        }
    }

    fn run_info(&self, board: &Board, r: &Run) -> Info {
        let item = board.items.iter().find(|i| i.id == r.id).expect("run comes from the board");
        self.info(item, None)
    }

    /// Assign layers to the rule that routes them. A rule may cover multiple layers and
    /// its uncoupled length limit then applies to those layers together.
    fn diff_pair(&mut self, board: &Board, p: &Pair, judged: &mut HashSet<Id>, items: &length::NetItems) {
        let (pos, neg) = (runs(items, p.pos), runs(items, p.neg));
        let mut seen = HashSet::new();
        let mut groups: Vec<(&Rule, HashMap<Layer, Coord>)> = vec![];
        for run in pos.iter().chain(&neg) {
            if !seen.insert(run.layer) {
                continue;
            }
            let Some(layer) = self.layer_name(run.layer, false) else { continue };
            let positive = Info { layer: Some(layer.clone()), ..Info::new(ObjectKind::Track).on(board, &self.nets, Some(p.pos)) };
            let negative = Info { layer: Some(layer), ..Info::new(ObjectKind::Track).on(board, &self.nets, Some(p.neg)) };
            let Some(rule) = applicable(self.rules, &RuleKind::DiffPairsRouting, &InPair { info: &positive, pair: Some(&p.name) }, None) else { continue };
            let clearance = world::copper_clearance(self.rules, &positive, &negative);
            if let Some((_, layers)) = groups.iter_mut().find(|(r, _)| std::ptr::eq(*r, rule)) {
                layers.insert(run.layer, clearance);
            } else {
                groups.push((rule, HashMap::from([(run.layer, clearance)])));
            }
        }
        for (rule, layers) in groups {
            self.check_pair_rule(board, p, rule, &layers, (&pos, &neg), judged);
        }
    }

    fn check_pair_rule(&mut self, board: &Board, p: &Pair, rule: &Rule, layers: &HashMap<Layer, Coord>, (pos, neg): (&[Run], &[Run]), judged: &mut HashSet<Id>) {
        let RuleValues::DiffPairsRouting(d) = rule.values() else { return };
        let tag = label(rule, "");
        let name = |n: NetId| board.net_name(n).unwrap_or("?").to_string();
        // A rule that names an impedance profile asks for the width and gap that profile solves
        // to on each layer, not its own numbers, unless Altium solved those from the profile.
        let solutions = coppercraft_model::impedance::asked(rule, &board.stack, &board.impedance);
        let profile = |layer: Layer| solutions.iter().find(|solution| solution.layer == layer);
        let mut found = vec![];
        for r in pos.iter().chain(neg).filter(|r| layers.contains_key(&r.layer)) {
            let Some(lname) = self.layer_name(r.layer, false) else { continue };
            let solved = profile(r.layer);
            let (min, max) = match solved {
                Some(solution) => (Some(solution.width), Some(solution.width)),
                None => {
                    let Some(w) = self.copper.pos(r.layer).and_then(|p| on_layer(&d.layers, self.rule_layers[p].as_ref())) else { continue };
                    (w.min.map(|l| l.0), w.max.map(|l| l.0))
                }
            };
            if min.or(max).is_some() {
                judged.insert(r.id);
            }
            if silent(rule) {
                continue;
            }
            // Interactive routing rounds widths to 10 nm; imported profile widths allow the DRC measurement tolerance.
            let slack = if solved.is_some() { SLACK as Coord } else { 5 };
            if min.is_some_and(|m| r.width < m.saturating_sub(slack)) || max.is_some_and(|m| r.width > m.saturating_add(slack)) {
                let want = match (solved, min, max) {
                    (Some(solution), _, _) => format!("{} (its impedance profile {})", mm_str(solution.width), rule.get("IMPEDANCEPROFILE").unwrap_or("")),
                    (_, Some(a), Some(b)) if a == b => mm_str(a),
                    (_, a, b) => format!("{}..{}", a.map_or("0".into(), mm_str), b.map_or("any".into(), mm_str)),
                };
                let message = format!("{tag}: pair {}: item {} on {lname} is {:.3} mm wide; the pair's tracks there must be {want}", p.name, r.id.0, to_mm(r.width));
                found.push(Violation { kind: Kind::DiffPair, message, at: r.mid(), items: vec![ItemRef::Item(r.id)] });
            }
        }
        if silent(rule) {
            return;
        }
        let gaps = &d.gaps;
        let rule_max = gaps.max_gap.or(gaps.preferred_gap).or(gaps.min_gap).map_or(0.0, |l| l.0 as f64);
        let gaps_of = |layer: Layer| -> Option<(f64, Option<f64>)> {
            let &clearance = layers.get(&layer)?;
            let profile_gap = profile(layer).and_then(|solution| solution.gap);
            let preferred = profile_gap.or(gaps.preferred_gap.or(gaps.min_gap).map(|length| length.0)).unwrap_or(0);
            let max_gap = profile_gap.map_or(rule_max, |gap| gaps.max_gap.map_or(gap, |max| max.0.max(gap)) as f64)
                .max(preferred as f64).max(clearance as f64);
            let min_gap = profile_gap.or(gaps.min_gap.map(|min| min.0)).map(|min| min as f64);
            Some((max_gap, min_gap))
        };
        let max_gap_on = |layer: Layer| gaps_of(layer).map(|(max, _)| max);
        let pads = [net_pads(board, p.pos), net_pads(board, p.neg)];
        let mut shortfall: Option<(f64, Violation)> = None;
        for (side, (mine, other, net)) in [(pos, neg, p.pos), (neg, pos, p.neg)].into_iter().enumerate() {
            let mut spans: Vec<Option<Vec<(f64, f64)>>> = Vec::with_capacity(mine.len());
            for r in mine {
                let Some((max_gap, min_gap)) = gaps_of(r.layer) else {
                    spans.push(None);
                    continue;
                };
                let (sp, least) = r.coupled_spans(other, max_gap);
                if let (Some(min), Some((gap, at, other_id))) = (min_gap, least)
                    && min - gap > SLACK
                    && shortfall.as_ref().is_none_or(|(worst, _)| min - gap > *worst)
                {
                    let message = format!("{tag}: pair {}: {} and {} are {} apart; the gap must be at least {}", p.name, name(p.pos), name(p.neg), mm3(gap.max(0.0)), mm3(min));
                    let items = vec![ItemRef::Item(r.id), ItemRef::Item(other_id)];
                    shortfall = Some((min - gap, Violation { kind: Kind::DiffPair, message, at, items }));
                }
                spans.push(Some(sp));
            }
            let lead = lead_in(mine, &spans, &pads[side], &pads[1 - side], &max_gap_on);
            let mut apart: Option<(f64, &Run, f64)> = None;
            let mut total = 0.0;
            for (i, r) in mine.iter().enumerate() {
                let Some(sp) = &spans[i] else { continue };
                let max_gap = max_gap_on(r.layer).unwrap_or(0.0);
                let coupled: f64 = sp.iter().map(|(lo, hi)| hi - lo).sum::<f64>().min(r.len);
                let uncoupled = (r.len - coupled - lead[i]).max(0.0);
                total += uncoupled;
                if apart.is_none_or(|(length, _, _)| uncoupled > length) {
                    apart = Some((uncoupled, r, max_gap));
                }
            }
            if let (Some(limit), Some((_, r, max_gap))) = (gaps.max_uncoupled_length.map(|l| l.0 as f64), apart)
                && total > limit + SLACK
            {
                let message = format!("{tag}: pair {}: {} runs {} apart from {} (more than {} from it); route the two side by side (pcb.route.diff_pair); at most {} may be uncoupled", p.name, name(net), mm3(total), name(if net == p.pos { p.neg } else { p.pos }), mm3(max_gap), mm3(limit));
                found.push(Violation { kind: Kind::DiffPair, message, at: r.mid(), items: vec![ItemRef::Item(r.id)] });
            }
        }
        if let Some((_, violation)) = shortfall {
            found.push(violation);
        }
        self.out.extend(found);
    }

    /// The routed nets under each MatchedLengths rule: (net, length, middle of its longest run,
    /// that run). A within-pair rule's groups are per pair (the second field names it).
    #[allow(clippy::type_complexity)]
    fn length_groups<'p>(&self, board: &Board, pairs: &'p [Pair], items: &length::NetItems) -> Vec<(&'a Rule, Option<&'p str>, Vec<(NetId, f64, Point, Id)>)> {
        let rules = of_kind(self.rules, &RuleKind::MatchedLengths);
        let per_net: Vec<Vec<(&'a Rule, Option<&'p str>, (NetId, f64, Point, Id))>> = (0..board.nets.len() as u32).into_par_iter().map(NetId).map(|net| {
            let rs = runs(items, net);
            let Some(longest) = rs.iter().max_by(|a, b| a.len.total_cmp(&b.len)) else { return vec![] };
            let info = self.run_info(board, longest);
            let pair = pairs.iter().find(|p| p.pos == net || p.neg == net).map(|p| p.name.as_str());
            let q = InPair { info: &info, pair };
            let mut measured = None;
            let mut out = vec![];
            // The best within-pair rule (for a net in a pair) and the best group rule, each.
            for within in [true, false] {
                let key = if within { pair } else { None };
                if within && key.is_none() {
                    continue;
                }
                let Some(&rule) = rules.iter().find(|r| within_pair(r) == within && r.applies(&q, None)) else { continue };
                let len = *measured.get_or_insert_with(|| length::length_of_with(board, net, &self.copper, items));
                out.push((rule, key, (net, len, longest.mid(), longest.id)));
            }
            out
        }).collect();
        let mut groups: Vec<(&'a Rule, Option<&'p str>, Vec<(NetId, f64, Point, Id)>)> = vec![];
        for (rule, key, entry) in per_net.into_iter().flatten() {
            match groups.iter_mut().find(|(r, p, _)| std::ptr::eq(*r, rule) && *p == key) {
                Some((_, _, list)) => list.push(entry),
                None => groups.push((rule, key, vec![entry])),
            }
        }
        groups
    }

    /// Nets under one MatchedLengths rule must be within its tolerance of the longest of them.
    fn matched_lengths(&mut self, board: &Board, pairs: &[Pair], items: &length::NetItems) {
        for (rule, pair, list) in self.length_groups(board, pairs, items) {
            let m = matched(rule);
            if m.use_delay == Some(true) {
                self.matched_delays(board, rule, m.delay_tolerance, pair, &list, items);
                continue;
            }
            let Some(tol) = m.tolerance.map(|t| t.0 as f64) else { continue };
            let Some(&(top, top_len, _, _)) = list.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else { continue };
            let tag = label(rule, &mm_str(tol as Coord));
            let name = |n: NetId| board.net_name(n).unwrap_or("?").to_string();
            for &(net, len, at, id) in &list {
                if top_len - len > tol + SLACK {
                    let within = pair.map(|p| format!("pair {p}: ")).unwrap_or_default();
                    let message = format!("{tag}: {within}net {} is {} long, {} shorter than {} ({}); lengthen it to within the tolerance", name(net), mm3(len), mm3(top_len - len), name(top), mm3(top_len));
                    self.out.push(Violation { kind: Kind::MatchedLength, message, at, items: vec![ItemRef::Item(id)] });
                }
            }
        }
    }

    /// [`Self::matched_lengths`] for a rule in delay units: `tol` ps of the slowest net.
    fn matched_delays(&mut self, board: &Board, rule: &Rule, tol: Option<f64>, pair: Option<&str>, list: &[(NetId, f64, Point, Id)], items: &length::NetItems) {
        /// Rounding of the tracks' ends to nanometres, ps.
        const SLACK_PS: f64 = 0.001;
        let Some(tol) = tol else { return };
        let tag = label(rule, &format!("{tol}ps"));
        let ps = match length::delays_with(board, list.iter().map(|e| e.0), &self.copper, items) {
            Ok(ps) => ps,
            Err(e) => {
                let message = format!("{tag}: the tolerance is a time, and how fast signals travel on this board is not known, so these nets are not checked: {e}");
                // One warning for the rule, however many pairs it covers.
                if !self.out.iter().any(|v| v.message == message) {
                    self.out.push(Violation { kind: Kind::UncheckedScope, message, at: pt(0, 0), items: vec![] });
                }
                return;
            }
        };
        let Some((top, slowest)) = ps.iter().map(|d| d.ps).enumerate().max_by(|a, b| a.1.total_cmp(&b.1)) else { return };
        let name = |n: NetId| board.net_name(n).unwrap_or("?").to_string();
        let within = pair.map(|p| format!("pair {p}: ")).unwrap_or_default();
        for (&(net, _, at, id), d) in list.iter().zip(&ps) {
            let short = slowest - d.ps;
            if short > tol + SLACK_PS && d.ps > 0.0 {
                let message = format!("{tag}: {within}net {} takes {:.3} ps, {short:.3} ps less than {} ({slowest:.3} ps); lengthen it by up to {} to within the tolerance", name(net), d.ps, name(list[top].0), mm3(short * d.nm_per_ps()));
                self.out.push(Violation { kind: Kind::MatchedLength, message, at, items: vec![ItemRef::Item(id)] });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_rules::values::{DiffPairGaps, DiffPairsRouting, LayerWidths};
    use coppercraft_rules::Length;

    fn board(rule: Rule) -> Board {
        let c = [pt(0, 0), pt(mm(40.0), 0), pt(mm(40.0), mm(20.0)), pt(0, mm(20.0))];
        let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        let nets = ["USB_P", "USB_N", "CLK"].iter().map(|n| Net { name: n.to_string() }).collect();
        Board { outline, nets, rules: vec![rule], ..Default::default() }
    }

    fn track(b: &mut Board, net: u32, a: Point, e: Point, width: Coord) {
        let id = Id(b.items.len() as u64 + 1);
        b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a, b: e, width } }.into());
    }

    fn add_item(b: &mut Board, net: u32, kind: pcb::Kind) -> Id {
        let id = Id(b.items.len() as u64 + 1);
        b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind }.into());
        id
    }

    fn trace(b: &mut Board, net: u32, layer: u8, a: (f64, f64), e: (f64, f64), width: f64) {
        add_item(b, net, pcb::Kind::Track { layer: Layer::Copper(layer), a: pt(mm(a.0), mm(a.1)), b: pt(mm(e.0), mm(e.1)), width: mm(width) });
    }

    fn pad_at(b: &mut Board, net: u32, at: (f64, f64)) {
        add_item(b, net, pcb::Kind::Pad(Pad { name: net.to_string(), at: pt(mm(at.0), mm(at.1)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
    }

    fn via_at(b: &mut Board, net: u32, at: (f64, f64)) {
        add_item(b, net, pcb::Kind::Via(Via { at: pt(mm(at.0), mm(at.1)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
    }

    fn slow_runs(board: &Board, net: NetId) -> Vec<Run> {
        board
            .items
            .iter()
            .filter(|i| i.net == Some(net))
            .filter_map(|i| match &i.kind {
                pcb::Kind::Track { layer, a, b, width } => Some(Run { id: i.id, layer: *layer, a: *a, b: *b, arc: None, width: *width, len: ((b.x - a.x) as f64).hypot((b.y - a.y) as f64) }),
                pcb::Kind::Arc { layer, arc, width } => Some(Run { id: i.id, layer: *layer, a: arc.centre, b: arc.centre, arc: Some(*arc), width: *width, len: arc.radius as f64 * arc.sweep.abs().to_radians() }),
                _ => None,
            })
            .collect()
    }

    fn run_key(r: &Run) -> (Id, Layer, Point, Point, Option<coppercraft_geom::Arc>, Coord, f64) {
        (r.id, r.layer, r.a, r.b, r.arc, r.width, r.len)
    }

    fn kinds(b: &Board) -> Vec<Kind> {
        check(b).into_iter().map(|v| v.kind).filter(|k| matches!(k, Kind::DiffPair | Kind::MatchedLength)).collect()
    }

    #[test]
    fn a_pair_must_keep_its_width_and_gap_and_stay_coupled() {
        let mut r = Rule::new(RuleKind::DiffPairsRouting, "DiffPairsRouting", 1);
        let w = LayerWidths { min: Some(Length(mm(0.2))), preferred: Some(Length(mm(0.2))), max: Some(Length(mm(0.2))) };
        let gaps = DiffPairGaps { min_gap: Some(Length(mm(0.15))), max_gap: Some(Length(mm(0.2))), preferred_gap: Some(Length(mm(0.15))), max_uncoupled_length: Some(Length(mm(5.0))) };
        r.set_values(&RuleValues::DiffPairsRouting(DiffPairsRouting { gaps, layers: vec![("TOPLAYER".into(), w)] }));
        // 20 mm side by side at 0.15 mm edge to edge (0.35 mm centres), then 3 mm apart: clean.
        let mut b = board(r);
        track(&mut b, 0, pt(mm(5.0), mm(10.0)), pt(mm(25.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(5.0), mm(10.35)), pt(mm(25.0), mm(10.35)), mm(0.2));
        track(&mut b, 0, pt(mm(25.0), mm(10.0)), pt(mm(28.0), mm(7.0)), mm(0.2));
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        // Too wide on the top layer.
        let mut wide = b.clone();
        let pcb::Kind::Track { width, .. } = &mut wide.items[0].kind else { unreachable!() };
        *width = mm(0.3);
        assert!(check(&wide).iter().any(|v| v.kind == Kind::DiffPair && v.message.contains("0.300 mm wide")), "{:?}", check(&wide));
        // Too close: 0.1 mm edge to edge.
        let mut close = b.clone();
        let pcb::Kind::Track { a, b: e, .. } = &mut close.items[1].kind else { unreachable!() };
        (a.y, e.y) = (mm(10.3), mm(10.3));
        assert!(check(&close).iter().any(|v| v.kind == Kind::DiffPair && v.message.contains("at least")), "{:?}", check(&close));
        // A long run apart: USB_P wanders 8 mm off on its own.
        track(&mut b, 0, pt(mm(28.0), mm(7.0)), pt(mm(36.0), mm(7.0)), mm(0.2));
        let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::DiffPair).collect();
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("USB_P runs"), "{}", v[0].message);
    }

    fn uncoupled_rule(limit: f64) -> Rule {
        let mut r = Rule::new(RuleKind::DiffPairsRouting, "DiffPairsRouting", 1);
        let w = LayerWidths { min: Some(Length(mm(0.2))), preferred: Some(Length(mm(0.2))), max: Some(Length(mm(0.2))) };
        let gaps = DiffPairGaps { min_gap: Some(Length(mm(0.15))), max_gap: Some(Length(mm(0.2))), preferred_gap: Some(Length(mm(0.15))), max_uncoupled_length: Some(Length(mm(limit))) };
        r.set_values(&RuleValues::DiffPairsRouting(DiffPairsRouting { gaps, layers: vec![("TOPLAYER".into(), w)] }));
        r
    }

    #[test]
    fn pad_fan_in_to_widely_spaced_pads_is_not_uncoupled_length() {
        let mut b = board(uncoupled_rule(0.1));
        pad_at(&mut b, 0, (5.0, 9.0));
        pad_at(&mut b, 1, (5.0, 11.0));
        track(&mut b, 0, pt(mm(5.0), mm(9.0)), pt(mm(6.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(5.0), mm(11.0)), pt(mm(6.0), mm(10.35)), mm(0.2));
        track(&mut b, 0, pt(mm(6.0), mm(10.0)), pt(mm(15.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(6.0), mm(10.35)), pt(mm(15.0), mm(10.35)), mm(0.2));
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        let side = |net: u32| b.items.iter().filter(|i| i.net == Some(NetId(net))).cloned().collect::<Vec<_>>();
        assert_eq!(pair_apart(&side(0), &side(1), &|_| Some(mm(0.2))), [0, 0]);
    }

    #[test]
    fn a_long_run_from_a_pad_is_still_uncoupled() {
        let mut b = board(uncoupled_rule(0.1));
        pad_at(&mut b, 0, (5.0, 9.0));
        pad_at(&mut b, 1, (5.0, 11.0));
        track(&mut b, 0, pt(mm(5.0), mm(9.0)), pt(mm(5.0), mm(3.0)), mm(0.2));
        track(&mut b, 0, pt(mm(5.0), mm(3.0)), pt(mm(6.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(5.0), mm(11.0)), pt(mm(6.0), mm(10.35)), mm(0.2));
        track(&mut b, 0, pt(mm(6.0), mm(10.0)), pt(mm(15.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(6.0), mm(10.35)), pt(mm(15.0), mm(10.35)), mm(0.2));
        let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::DiffPair).collect();
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("USB_P runs") && v[0].message.contains("may be uncoupled"), "{}", v[0].message);
    }

    #[test]
    fn a_partner_pad_far_off_does_not_excuse_a_long_lead() {
        let mut b = board(uncoupled_rule(0.1));
        pad_at(&mut b, 0, (5.0, 9.0));
        pad_at(&mut b, 1, (5.0, 40.0));
        track(&mut b, 0, pt(mm(5.0), mm(9.0)), pt(mm(25.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(5.0), mm(40.0)), pt(mm(25.0), mm(10.35)), mm(0.2));
        track(&mut b, 0, pt(mm(25.0), mm(10.0)), pt(mm(35.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(25.0), mm(10.35)), pt(mm(35.0), mm(10.35)), mm(0.2));
        let v = check(&b);
        assert!(v.iter().any(|v| v.message.contains("USB_P runs")), "{v:?}");
    }

    #[test]
    fn a_partner_pad_on_another_layer_does_not_shrink_the_lead_in_bound() {
        let mut b = board(uncoupled_rule(0.1));
        pad_at(&mut b, 0, (5.0, 9.0));
        pad_at(&mut b, 1, (5.0, 11.0));
        // USB_N also has a pad on the bottom, nearer the top pads than its top partner.
        add_item(&mut b, 1, pcb::Kind::Pad(Pad { name: "B".into(), at: pt(mm(5.0), mm(10.0)), angle: 0.0, layer: Layer::Copper(1), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(1)) }));
        track(&mut b, 0, pt(mm(5.0), mm(9.0)), pt(mm(6.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(5.0), mm(11.0)), pt(mm(6.0), mm(10.35)), mm(0.2));
        track(&mut b, 0, pt(mm(6.0), mm(10.0)), pt(mm(15.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(6.0), mm(10.35)), pt(mm(15.0), mm(10.35)), mm(0.2));
        assert_eq!(apart_of(&b), [0, 0]);
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
    }

    /// What the two sides have apart from each other, on a board whose sides never couple in part.
    fn apart_of(b: &Board) -> [Coord; 2] {
        let side = |net: u32| b.items.iter().filter(|i| i.net == Some(NetId(net))).cloned().collect::<Vec<_>>();
        pair_apart(&side(0), &side(1), &|_| Some(mm(0.2)))
    }

    /// The fan-in of `pad_fan_in_to_widely_spaced_pads_is_not_uncoupled_length`, on copper layer `layer`.
    fn fan_in(b: &mut Board, layer: u8) {
        pad_at(b, 0, (5.0, 9.0));
        pad_at(b, 1, (5.0, 11.0));
        trace(b, 0, layer, (5.0, 9.0), (6.0, 10.0), 0.2);
        trace(b, 1, layer, (5.0, 11.0), (6.0, 10.35), 0.2);
        trace(b, 0, layer, (6.0, 10.0), (15.0, 10.0), 0.2);
        trace(b, 1, layer, (6.0, 10.35), (15.0, 10.35), 0.2);
    }

    #[test]
    fn sides_that_never_come_together_have_no_lead_in() {
        let mut b = board(uncoupled_rule(0.1));
        pad_at(&mut b, 0, (5.0, 9.0));
        pad_at(&mut b, 1, (5.0, 14.0));
        trace(&mut b, 0, 0, (5.0, 9.0), (15.0, 9.0), 0.2);
        trace(&mut b, 1, 0, (5.0, 14.0), (15.0, 14.0), 0.2);
        assert_eq!(apart_of(&b), [mm(10.0), mm(10.0)]);
        assert!(check(&b).iter().any(|v| v.message.contains("USB_P runs")), "{:?}", check(&b));
    }

    #[test]
    fn only_the_end_that_reaches_the_coupled_stretch_has_a_lead_in() {
        let mut b = board(uncoupled_rule(0.1));
        fan_in(&mut b, 0);
        // Stubs from two more pads, which stop before they meet anything.
        pad_at(&mut b, 0, (30.0, 9.0));
        pad_at(&mut b, 1, (30.0, 14.0));
        trace(&mut b, 0, 0, (30.0, 9.0), (25.0, 9.0), 0.2);
        trace(&mut b, 1, 0, (30.0, 14.0), (25.0, 14.0), 0.2);
        assert_eq!(apart_of(&b), [mm(5.0), mm(5.0)]);
    }

    #[test]
    fn a_lead_that_changes_layer_before_it_couples_is_counted() {
        let mut b = board(uncoupled_rule(0.1));
        pad_at(&mut b, 0, (5.0, 9.0));
        pad_at(&mut b, 1, (5.0, 11.0));
        trace(&mut b, 0, 0, (5.0, 9.0), (6.0, 9.0), 0.2);
        trace(&mut b, 1, 0, (5.0, 11.0), (6.0, 11.0), 0.2);
        via_at(&mut b, 0, (6.0, 9.0));
        via_at(&mut b, 1, (6.0, 11.0));
        trace(&mut b, 0, 1, (6.0, 9.0), (7.0, 10.0), 0.2);
        trace(&mut b, 1, 1, (6.0, 11.0), (7.0, 10.35), 0.2);
        trace(&mut b, 0, 1, (7.0, 10.0), (15.0, 10.0), 0.2);
        trace(&mut b, 1, 1, (7.0, 10.35), (15.0, 10.35), 0.2);
        // On purpose: a lead-in is followed on the pad's own layer only, so what runs from the pad
        // to the via, and on from there, is uncoupled length.
        assert!(apart_of(&b).iter().all(|apart| *apart > mm(2.0)), "{:?}", apart_of(&b));
    }

    #[test]
    fn a_pad_starts_a_lead_in_only_on_a_layer_it_has_copper_on() {
        let mut b = board(uncoupled_rule(0.1));
        fan_in(&mut b, 1);
        assert!(apart_of(&b).iter().all(|apart| *apart > mm(1.0)), "{:?}", apart_of(&b));
        assert!(check(&b).iter().any(|v| v.message.contains("USB_P runs")), "{:?}", check(&b));
        // Through-hole pads are on both.
        for i in &mut b.items {
            if let pcb::Kind::Pad(p) = &mut i.kind {
                p.layer = Layer::MultiLayer;
                p.hole = Some(pcb::Hole { diameter: mm(0.5), slot: None, plated: true });
            }
        }
        assert_eq!(apart_of(&b), [0, 0]);
    }

    /// A pad of `net` centred on (6.2, 10), for tracks to end on.
    fn mid_pad(b: &mut Board, net: u32, layer: u8, shape: PadShape, size: (f64, f64)) {
        add_item(b, net, pcb::Kind::Pad(Pad { name: "TP".into(), at: pt(mm(6.2), mm(10.0)), angle: 0.0, layer: Layer::Copper(layer), shape, size: pt(mm(size.0), mm(size.1)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
    }

    /// The fan-in with USB_P's lead broken at (6, 10) and taken up again at (6.4, 10).
    fn broken_fan_in(b: &mut Board, coupled_from: f64) {
        pad_at(b, 0, (5.0, 9.0));
        pad_at(b, 1, (5.0, 11.0));
        trace(b, 0, 0, (5.0, 9.0), (6.0, 10.0), 0.2);
        trace(b, 0, 0, (6.4, 10.0), (15.0, 10.0), 0.2);
        trace(b, 1, 0, (5.0, 11.0), (coupled_from, 10.35), 0.2);
        trace(b, 1, 0, (coupled_from, 10.35), (15.0, 10.35), 0.2);
    }

    #[test]
    fn a_lead_in_goes_on_through_a_pad_that_both_track_ends_are_on() {
        let mut b = board(uncoupled_rule(0.1));
        broken_fan_in(&mut b, 6.4);
        mid_pad(&mut b, 0, 0, PadShape::Round, (1.0, 1.0));
        assert_eq!(apart_of(&b), [0, 0]);
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
    }

    #[test]
    fn what_a_lead_in_crosses_in_a_pad_counts_towards_its_bound() {
        let mut b = board(uncoupled_rule(0.1));
        pad_at(&mut b, 0, (5.0, 9.0));
        pad_at(&mut b, 1, (5.0, 11.0));
        // Both ends are in the corners of a square pad, too far from its middle to start there.
        add_item(&mut b, 0, pcb::Kind::Pad(Pad { name: "TP".into(), at: pt(mm(6.0), mm(10.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) }));
        trace(&mut b, 0, 0, (5.0, 9.0), (5.55, 9.55), 0.2);
        trace(&mut b, 0, 0, (6.45, 9.55), (8.0, 10.0), 0.2);
        trace(&mut b, 0, 0, (8.0, 10.0), (15.0, 10.0), 0.2);
        trace(&mut b, 1, 0, (5.0, 11.0), (8.0, 10.35), 0.2);
        trace(&mut b, 1, 0, (8.0, 10.35), (15.0, 10.35), 0.2);
        // Of the 2 mm to the partner pad, 0.778 go to the pad and 0.9 across it, which leaves
        // 0.322 of the 1.614 mm before the sides couple.
        let apart = apart_of(&b)[0];
        assert!((apart - mm(1.292)).abs() < mm(0.002), "{apart}");
    }

    #[test]
    fn track_ends_that_share_no_pad_of_their_net_and_layer_are_not_joined() {
        let never = |what: &str, add: &dyn Fn(&mut Board)| {
            let mut b = board(uncoupled_rule(0.1));
            broken_fan_in(&mut b, 6.4);
            add(&mut b);
            assert!(apart_of(&b)[0] > mm(1.0), "{what}: {:?}", apart_of(&b));
        };
        never("no pad", &|_| {});
        never("the other net's pad", &|b| mid_pad(b, 1, 0, PadShape::Round, (1.0, 1.0)));
        never("a pad on the other side", &|b| mid_pad(b, 0, 1, PadShape::Round, (1.0, 1.0)));
        never("a narrow pad both ends are near but not on", &|b| mid_pad(b, 0, 0, PadShape::Rect, (0.3, 1.0)));
    }

    #[test]
    fn a_track_end_just_off_a_pad_is_not_a_lead_in_from_it() {
        let mut b = board(uncoupled_rule(0.1));
        pad_at(&mut b, 0, (5.0, 9.0));
        pad_at(&mut b, 1, (5.0, 11.0));
        trace(&mut b, 0, 0, (5.0, 9.0), (6.0, 10.0), 0.2);
        trace(&mut b, 1, 0, (5.0, 11.0), (6.0, 10.35), 0.2);
        trace(&mut b, 0, 0, (6.0, 10.0), (15.0, 10.0), 0.2);
        trace(&mut b, 1, 0, (6.0, 10.35), (15.0, 10.35), 0.2);
        // A long pad of USB_P lies by a branch that stops short of its copper: the branch is
        // uncoupled length, not a fan-in from that pad.
        add_item(&mut b, 0, pcb::Kind::Pad(Pad { name: "TP".into(), at: pt(mm(15.0), mm(8.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(2.0), mm(0.4)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) }));
        trace(&mut b, 0, 0, (15.0, 8.9), (15.0, 10.0), 0.2);
        let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::DiffPair).collect();
        assert!(v.iter().any(|v| v.message.contains("USB_P runs")), "{v:?}");
    }

    fn widths(min: f64, max: f64) -> LayerWidths {
        LayerWidths { min: Some(Length(mm(min))), preferred: None, max: Some(Length(mm(max))) }
    }

    fn pair_rule(layers: Vec<(String, LayerWidths)>) -> Rule {
        let mut r = Rule::new(RuleKind::DiffPairsRouting, "Pairs", 1);
        r.set_values(&RuleValues::DiffPairsRouting(DiffPairsRouting { gaps: DiffPairGaps::default(), layers }));
        r
    }

    fn width_rule(min: f64, max: f64, layers: Vec<(String, LayerWidths)>) -> Rule {
        use coppercraft_rules::values::{Width, WidthLimits};
        let mut r = Rule::new(RuleKind::Width, "Single", 1);
        let limits = WidthLimits { min: Some(Length(mm(min))), max: Some(Length(mm(max))), ..Default::default() };
        r.set_values(&RuleValues::Width(Width { limits, layers }));
        r
    }

    /// The kind and item of each width error, from either rule.
    fn width_errors(b: &Board) -> Vec<(Kind, ItemRef)> {
        check(b).into_iter().filter(|v| v.kind == Kind::Width || v.message.contains("wide;")).map(|v| (v.kind, v.items[0].clone())).collect()
    }

    #[test]
    fn a_pairs_width_is_for_its_pair_rule_and_not_for_a_width_rule() {
        let mut b = board(pair_rule(vec![("TOPLAYER".into(), widths(0.07, 0.08))]));
        b.rules.push(width_rule(0.1, 0.2, vec![]));
        track(&mut b, 0, pt(mm(5.0), mm(10.0)), pt(mm(25.0), mm(10.0)), mm(0.075));
        track(&mut b, 1, pt(mm(5.0), mm(10.3)), pt(mm(25.0), mm(10.3)), mm(0.15));
        track(&mut b, 2, pt(mm(5.0), mm(15.0)), pt(mm(25.0), mm(15.0)), mm(0.075));
        let item = |i: u64| ItemRef::Item(Id(i));
        // USB_P is as its pair rule wants, USB_N fits only the Width rule, CLK is in no pair.
        assert_eq!(width_errors(&b), [(Kind::Width, item(3)), (Kind::DiffPair, item(2))]);
        // A pair rule that gives no width for the layer, is off, or is for other pairs, leaves
        // the pair to the Width rule: no track goes unchecked.
        for change in [
            |r: &mut Rule| *r = pair_rule(vec![("BOTTOMLAYER".into(), widths(0.07, 0.08))]),
            |r: &mut Rule| r.set_enabled(false),
            |r: &mut Rule| r.set_scope1("InDifferentialPair('ETH')"),
        ] {
            let mut other = b.clone();
            change(&mut other.rules[0]);
            assert_eq!(width_errors(&other), [(Kind::Width, item(1)), (Kind::Width, item(3))], "{:?}", other.rules[0]);
        }
    }

    #[test]
    fn nets_named_like_a_pair_are_one_only_on_a_board_that_defines_none() {
        let mut r = pair_rule(vec![("TOPLAYER".into(), widths(0.1, 0.12))]);
        r.set("MINLIMIT", "0.5mm");
        let mut b = board(r);
        b.rules.push(width_rule(0.1016, 0.3, vec![]));
        b.nets.extend(["ETH_A", "ETH_B"].map(|n| Net { name: n.into() }));
        // Both couples are too thin for either rule and 0.25 mm apart, under the pair rule's 0.5 mm.
        for (net, y) in [(0, 10.0), (1, 10.3), (3, 15.0), (4, 15.3)] {
            track(&mut b, net, pt(mm(5.0), mm(y)), pt(mm(25.0), mm(y)), mm(0.05));
        }
        let item = |i: u64| ItemRef::Item(Id(i));
        // No pair is defined, so USB_P and USB_N are one by name.
        assert_eq!(width_errors(&b), [(Kind::Width, item(3)), (Kind::Width, item(4)), (Kind::DiffPair, item(1)), (Kind::DiffPair, item(2))]);
        assert_eq!(kinds(&b).len(), 3, "two widths and a gap: {:?}", check(&b));
        // ETH is defined: it is the only pair, and the USB nets are for the Width rule.
        b.pairs.push(pcb::DiffPair { name: "ETH".into(), positive: "ETH_A".into(), negative: "ETH_B".into() });
        assert_eq!(width_errors(&b), [(Kind::Width, item(1)), (Kind::Width, item(2)), (Kind::DiffPair, item(3)), (Kind::DiffPair, item(4))]);
        assert_eq!(kinds(&b).len(), 3, "two widths and a gap: {:?}", check(&b));
    }

    #[test]
    fn matched_lengths_pairs_follow_defined_pairs() {
        let mut r = Rule::new(RuleKind::MatchedLengths, "Skew", 1);
        r.set_scope1("All");
        r.set_values(&RuleValues::MatchedLengths(MatchedLengths { tolerance: Some(Length(mm(0.1))), within_pair: Some(true), ..Default::default() }));
        let mut b = board(r);
        b.nets.extend(["ETH_A", "ETH_B"].map(|n| Net { name: n.into() }));
        b.pairs.push(pcb::DiffPair { name: "ETH".into(), positive: "ETH_A".into(), negative: "ETH_B".into() });
        // USB_P and USB_N are named like a pair but 0.5 mm apart in length; ETH is even.
        track(&mut b, 0, pt(mm(5.0), mm(2.0)), pt(mm(25.0), mm(2.0)), mm(0.2));
        track(&mut b, 1, pt(mm(5.0), mm(3.0)), pt(mm(24.5), mm(3.0)), mm(0.2));
        track(&mut b, 3, pt(mm(5.0), mm(8.0)), pt(mm(20.0), mm(8.0)), mm(0.2));
        track(&mut b, 4, pt(mm(5.0), mm(9.0)), pt(mm(20.0), mm(9.0)), mm(0.2));
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        let groups = length_groups(&b);
        assert_eq!(groups.len(), 1, "{groups:?}");
        assert_eq!(groups[0].pair.as_deref(), Some("ETH"));
        // Without definitions, nets named like a pair are pairs again.
        b.pairs.clear();
        let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::MatchedLength).collect();
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("pair USB: net USB_N") && v[0].message.contains("0.500 mm shorter"), "{}", v[0].message);
        assert!(length_groups(&b).iter().any(|g| g.pair.as_deref() == Some("USB")));
    }

    /// An Altium board whose batch DRC leaves the pair rules out.
    #[test]
    fn a_pair_rule_that_is_not_checked_keeps_its_tracks_and_reports_nothing() {
        let mut r = pair_rule(vec![("TOPLAYER".into(), widths(0.1, 0.12))]);
        r.set("MINLIMIT", "0.5mm");
        let mut b = board(r);
        b.rules.push(width_rule(0.1016, 0.3, vec![]));
        track(&mut b, 0, pt(mm(5.0), mm(10.0)), pt(mm(25.0), mm(10.0)), mm(0.1));
        track(&mut b, 1, pt(mm(5.0), mm(10.3)), pt(mm(25.0), mm(10.3)), mm(0.05));
        track(&mut b, 2, pt(mm(5.0), mm(15.0)), pt(mm(25.0), mm(15.0)), mm(0.1));
        // USB_N is too thin for the pair rule and the two are too close, but only CLK is judged by Width.
        assert_eq!(kinds(&b), [Kind::DiffPair, Kind::DiffPair]);
        b.rules[0].set("DRCCHECK", "FALSE");
        assert_eq!(width_errors(&b), [(Kind::Width, ItemRef::Item(Id(3)))]);
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        assert!(!evaluated_rules(&b).iter().any(|(k, _)| *k == RuleKind::DiffPairsRouting));
        // It says nothing of its scope either.
        b.rules[0].set_scope1("IsBGA");
        assert!(!check(&b).iter().any(|v| v.kind == Kind::UncheckedScope), "{:?}", check(&b));
    }

    #[test]
    fn a_rules_width_for_one_layer_is_used_on_that_layer_alone() {
        use coppercraft_model::pcb::{LayerStack, StackKind, StackLayer};
        // A plane under the top, then two signal layers Altium numbers the other way round.
        let ids = [(Layer::Copper(0), 1), (Layer::Plane(0), 39), (Layer::Copper(2), 3), (Layer::Copper(3), 2), (Layer::Copper(4), 32)];
        let row = |(layer, id)| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind: if id == 39 { StackKind::Plane } else { StackKind::Signal }, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: Some(id) };
        let on = |rules: Vec<Rule>| {
            let mut b = board(rules[0].clone());
            (b.rules, b.stack) = (rules, LayerStack { layers: ids.map(row).into() });
            for (i, (net, l)) in [(0, 0), (0, 2), (0, 3), (0, 4), (2, 0), (2, 2), (2, 3), (2, 4)].into_iter().enumerate() {
                let y = mm(2.0 + i as f64);
                track(&mut b, net, pt(mm(5.0), y), pt(mm(9.0), y), mm(0.1));
                let pcb::Kind::Track { layer, .. } = &mut b.items[i].kind else { unreachable!() };
                *layer = Layer::Copper(l);
            }
            b
        };
        // 0.1 mm is wrong only for MIDLAYER1, which is the fourth copper layer.
        let only = |kind, i: u64| vec![(kind, ItemRef::Item(Id(i)))];
        let mid = |min, max| vec![("MIDLAYER1".to_string(), widths(min, max)), ("MIDLAYER7".to_string(), widths(9.0, 9.0))];
        let single = on(vec![width_rule(0.05, 0.5, mid(0.2, 0.3))]);
        let found = width_errors(&single);
        assert_eq!(found, [only(Kind::Width, 3), only(Kind::Width, 7)].concat());
        let all: Vec<_> = ["TOPLAYER", "MIDLAYER1", "MIDLAYER2", "BOTTOMLAYER"].map(|l| (l.to_string(), if l == "MIDLAYER1" { widths(0.2, 0.3) } else { widths(0.1, 0.1) })).into();
        assert_eq!(width_errors(&on(vec![pair_rule(all), width_rule(0.05, 0.5, vec![])])), only(Kind::DiffPair, 3));
        // A value the layer leaves out is the whole rule's: 0.1 mm is under 0.15 there and not elsewhere.
        let some = LayerWidths { max: Some(Length(mm(0.3))), ..Default::default() };
        assert_eq!(width_errors(&on(vec![width_rule(0.15, 0.5, vec![("MIDLAYER1".into(), some)])])).len(), 8);
        // New tracks and the width picker follow the same limits.
        let world = crate::world::World::new(&single);
        let range = |l: usize| world.width_range(&world.info(&single, ObjectKind::Track, Some(NetId(2)), Some(l), None));
        assert_eq!([2, 3].map(range), [(Some(mm(0.05)), Some(mm(0.5))), (Some(mm(0.2)), Some(mm(0.3)))]);
        // RoutingLayers names layers the same way.
        let mut allowed = Rule::new(RuleKind::RoutingLayers, "Layers", 1);
        allowed.set("MID LAYER 1_V5", "FALSE");
        let off: Vec<_> = check(&on(vec![allowed])).into_iter().filter(|v| v.kind == Kind::RoutingLayer).map(|v| v.items[0].clone()).collect();
        assert_eq!(off, [3, 7].map(|i| ItemRef::Item(Id(i))));
    }

    #[test]
    fn a_board_whose_layer_numbers_were_not_kept_says_what_is_not_checked() {
        let mut b = board(width_rule(0.05, 0.5, vec![("MIDLAYER1".into(), widths(0.2, 0.3))]));
        let row = |i| coppercraft_model::pcb::StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{i}"), kind: coppercraft_model::pcb::StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        b.stack.layers = (0..4).map(row).collect();
        track(&mut b, 2, pt(mm(5.0), mm(5.0)), pt(mm(9.0), mm(5.0)), mm(0.1));
        let pcb::Kind::Track { layer, .. } = &mut b.items[0].kind else { unreachable!() };
        *layer = Layer::Copper(1);
        assert_eq!(width_errors(&b).len(), 1, "a board made here counts its layers from the top");
        b.imported = 9;
        assert!(width_errors(&b).is_empty());
        let said: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::UncheckedScope).map(|v| v.message).collect();
        assert!(said.len() == 1 && said[0].contains("Single") && said[0].contains("import the Altium board again"), "{said:?}");
    }

    #[test]
    fn a_net_outside_its_length_rules_limits_is_flagged() {
        let mut r = Rule::new(RuleKind::Length, "Length", 1);
        r.set_scope1("InNet('CLK')");
        r.set("MINLIMIT", coppercraft_rules::format_length(mm(10.0)));
        r.set("MAXLIMIT", coppercraft_rules::format_length(mm(30.0)));
        let mut b = board(r);
        track(&mut b, 2, pt(mm(5.0), mm(15.0)), pt(mm(20.0), mm(15.0)), mm(0.2));
        // USB_P is outside the rule's scope however long it is.
        track(&mut b, 0, pt(mm(1.0), mm(5.0)), pt(mm(2.0), mm(5.0)), mm(0.2));
        let lens = |b: &Board| check(b).into_iter().filter(|v| v.kind == Kind::NetLength).map(|v| v.message).collect::<Vec<_>>();
        assert!(lens(&b).is_empty(), "{:?}", lens(&b));
        let end = |b: &mut Board, x: f64| {
            let pcb::Kind::Track { b: e, .. } = &mut b.items[0].kind else { unreachable!() };
            e.x = mm(x);
        };
        end(&mut b, 8.0);
        let v = lens(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("net CLK is 3.000 mm long") && v[0].contains("7.000 mm under the 10.000 mm minimum"), "{}", v[0]);
        end(&mut b, 40.0);
        let v = lens(&b);
        assert!(v[0].contains("over the 30.000 mm maximum"), "{v:?}");
    }

    #[test]
    fn a_rule_naming_an_impedance_profile_takes_its_width_and_gap() {
        use coppercraft_model::impedance::{resolve, ImpedanceProfile};
        use coppercraft_model::pcb::{LayerStack, StackKind, StackLayer};
        let cu = |n: u8, kind| StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{}", n + 1), kind, thickness: 35_000, material: "Copper".into(), dielectric_constant: None, ply: None, altium: None };
        let diel = StackLayer { layer: None, name: "Diel".into(), kind: StackKind::Dielectric, thickness: 200_000, material: "FR-4".into(), dielectric_constant: Some(4.3), ply: None, altium: None };
        let stack = LayerStack { layers: vec![cu(0, StackKind::Signal), diel, cu(1, StackKind::Plane)] };
        let profile = ImpedanceProfile { name: "90R".into(), differential: true, target: 90.0, gap: Some(mm(0.2)), ..Default::default() };
        let (pw, pg) = resolve(&stack, std::slice::from_ref(&profile), "90R", Layer::Copper(0)).expect("solves on the top layer");
        assert_eq!(pg, Some(mm(0.2)));
        // The rule's own numbers (0.5 mm wide, 0.1 mm gap) give way to the profile's.
        let mut r = Rule::new(RuleKind::DiffPairsRouting, "DiffPairsRouting", 1);
        let w = LayerWidths { min: Some(Length(mm(0.5))), preferred: Some(Length(mm(0.5))), max: Some(Length(mm(0.5))) };
        let gaps = DiffPairGaps { min_gap: Some(Length(mm(0.1))), max_gap: None, preferred_gap: Some(Length(mm(0.1))), max_uncoupled_length: Some(Length(mm(1.0))) };
        r.set_values(&RuleValues::DiffPairsRouting(DiffPairsRouting { gaps, layers: vec![("TOPLAYER".into(), w)] }));
        r.set_scope1("OnLayer('Top Layer')");
        r.set("IMPEDANCEPROFILE", "90R");
        let mut b = board(r);
        (b.stack, b.impedance) = (stack, vec![profile]);
        let pitch = pw + mm(0.2);
        track(&mut b, 0, pt(mm(5.0), mm(10.0)), pt(mm(25.0), mm(10.0)), pw);
        track(&mut b, 1, pt(mm(5.0), mm(10.0) + pitch), pt(mm(25.0), mm(10.0) + pitch), pw);
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        // The second layer has no profile solution and uses its raw 0.1 mm gap.
        assert!(resolve(&b.stack, &b.impedance, "90R", Layer::Copper(1)).is_none());
        let mut bottom = Rule::new(RuleKind::DiffPairsRouting, "Bottom pair", 2);
        bottom.set_scope1("OnLayer('Bottom Layer')");
        bottom.set_values(&RuleValues::DiffPairsRouting(DiffPairsRouting {
            gaps: DiffPairGaps { min_gap: Some(Length(mm(0.1))), max_gap: None, preferred_gap: Some(Length(mm(0.1))), max_uncoupled_length: Some(Length(mm(1.0))) },
            layers: vec![("BOTTOMLAYER".into(), LayerWidths { min: Some(Length(mm(0.5))), preferred: Some(Length(mm(0.5))), max: Some(Length(mm(0.5))) })],
        }));
        b.rules.push(bottom);
        let mut bottom_clearance = Rule::new(RuleKind::Clearance, "Bottom clearance", 1);
        bottom_clearance.set_scope1("OnLayer('Bottom Layer')");
        bottom_clearance.set("GAP", "0.1mm");
        b.rules.push(bottom_clearance);
        let base = b.items.len();
        track(&mut b, 0, pt(mm(5.0), mm(5.0)), pt(mm(15.0), mm(5.0)), mm(0.5));
        track(&mut b, 1, pt(mm(5.0), mm(5.6)), pt(mm(15.0), mm(5.6)), mm(0.5));
        for item in &mut b.items[base..] {
            let pcb::Kind::Track { layer, .. } = &mut item.kind else { unreachable!() };
            *layer = Layer::Copper(1);
        }
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        let mut reversed = b.clone();
        reversed.items.reverse();
        assert!(kinds(&reversed).is_empty(), "{:?}", check(&reversed));
        // At the rule's own 0.5 mm the pair is now the wrong width, named after the profile.
        let mut wide = b.clone();
        let pcb::Kind::Track { width, .. } = &mut wide.items[0].kind else { unreachable!() };
        *width = mm(0.5);
        assert!(check(&wide).iter().any(|v| v.kind == Kind::DiffPair && v.message.contains("impedance profile 90R")), "{:?}", check(&wide));
        // A rule from Altium keeps the numbers Altium solved, until the profile's target changes.
        let mut altiums = wide.clone();
        altiums.items.truncate(1);
        for (k, v) in [("IMPEDANCEPROFILEDRIVEN", "TRUE"), ("IMPEDANCEPROFILEID", "{BDEF7C71-D2E7-4D47-A912-49F6A8C457FD}"), ("IMPEDANCEPROFILEVALUE", "90.000000")] {
            altiums.rules[0].set(k, v);
        }
        let named = |b: &Board| check(b).iter().any(|v| v.message.contains("impedance profile 90R"));
        assert!(!named(&altiums), "{:?}", check(&altiums));
        altiums.impedance[0].target = 85.0;
        assert!(named(&altiums), "{:?}", check(&altiums));
        // 0.15 mm apart passes the rule's 0.1 mm but not the profile's 0.2 mm.
        let mut close = b.clone();
        let pcb::Kind::Track { a, b: e, .. } = &mut close.items[1].kind else { unreachable!() };
        (a.y, e.y) = (mm(10.0) + pw + mm(0.15), mm(10.0) + pw + mm(0.15));
        assert!(check(&close).iter().any(|v| v.kind == Kind::DiffPair && v.message.contains("at least 0.200")), "{:?}", check(&close));
        // Generic clearance can make the router widen the gap and it still counts as coupled.
        let mut clear = b.clone();
        let mut clearance = Rule::new(RuleKind::Clearance, "Top clearance", 1);
        clearance.set_scope1("OnLayer('Top Layer')");
        clearance.set("GAP", "0.23mm");
        clear.rules.push(clearance);
        let pcb::Kind::Track { a, b: e, .. } = &mut clear.items[1].kind else { unreachable!() };
        (a.y, e.y) = (mm(10.0) + pw + mm(0.23), mm(10.0) + pw + mm(0.23));
        assert!(kinds(&clear).is_empty(), "{:?}", check(&clear));
        // New track under a Width rule naming the profile starts at the solved width.
        let mut wr = Rule::new(RuleKind::Width, "Width", 1);
        wr.set("IMPEDANCEPROFILE", "90R");
        wr.set("MINLIMIT", "0.5mm");
        wr.set("MAXLIMIT", "0.5mm");
        b.rules.push(wr);
        assert!(!check(&b).iter().any(|violation| violation.kind == Kind::Width), "{:?}", check(&b));
        let world = crate::world::World::new(&b);
        let info = world.info(&b, ObjectKind::Track, Some(NetId(0)), Some(0), None);
        let solved = Some((pw + 5).div_euclid(10) * 10);
        assert_eq!(world.width_on(&info, 0), solved);
        assert_eq!(world.preferred_width(&info), solved);
        assert_eq!(world.width_range(&info), (solved, solved));
        assert_eq!(crate::world::track_width_range(&b, Some(NetId(0)), Layer::Copper(0)), (solved, solved));
    }

    #[test]
    fn nets_under_a_matched_lengths_rule_stay_within_its_tolerance() {
        let mut r = Rule::new(RuleKind::MatchedLengths, "MatchedLengths", 1);
        r.set_scope1("InDifferentialPair('USB')");
        r.set_values(&RuleValues::MatchedLengths(MatchedLengths { tolerance: Some(Length(mm(0.5))), within_pair: None, ..Default::default() }));
        let mut b = board(r);
        track(&mut b, 0, pt(mm(5.0), mm(10.0)), pt(mm(25.0), mm(10.0)), mm(0.2));
        track(&mut b, 1, pt(mm(5.0), mm(11.0)), pt(mm(24.7), mm(11.0)), mm(0.2));
        // CLK is not in a pair, so the rule does not reach it however short it is.
        track(&mut b, 2, pt(mm(5.0), mm(15.0)), pt(mm(6.0), mm(15.0)), mm(0.2));
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        let pcb::Kind::Track { b: e, .. } = &mut b.items[1].kind else { unreachable!() };
        e.x = mm(24.0);
        let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::MatchedLength).collect();
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("USB_N") && v[0].message.contains("1.000 mm shorter"), "{}", v[0].message);
    }

    #[test]
    fn one_within_pair_rule_checks_every_pairs_skew_beside_a_group_rule() {
        let ml = |name: &str, priority, tol: f64, within| {
            let mut r = Rule::new(RuleKind::MatchedLengths, name, priority);
            r.set_scope1("All");
            r.set_values(&RuleValues::MatchedLengths(MatchedLengths { tolerance: Some(Length(mm(tol))), within_pair: Some(within), ..Default::default() }));
            r
        };
        let mut b = board(ml("Skew", 1, 0.1, true));
        b.rules.push(ml("Bus", 2, 6.0, false));
        b.nets = ["USB_P", "USB_N", "ETH_P", "ETH_N"].iter().map(|n| Net { name: n.to_string() }).collect();
        // USB is 0.5 mm out within its pair; ETH is 0.05 mm out, inside the skew tolerance.
        track(&mut b, 0, pt(mm(5.0), mm(2.0)), pt(mm(25.0), mm(2.0)), mm(0.2));
        track(&mut b, 1, pt(mm(5.0), mm(3.0)), pt(mm(24.5), mm(3.0)), mm(0.2));
        track(&mut b, 2, pt(mm(5.0), mm(8.0)), pt(mm(20.0), mm(8.0)), mm(0.2));
        track(&mut b, 3, pt(mm(5.0), mm(9.0)), pt(mm(19.95), mm(9.0)), mm(0.2));
        let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::MatchedLength).collect();
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("pair USB: net USB_N") && v[0].message.contains("0.500 mm shorter"), "{}", v[0].message);
        // The same nets also answer to the group rule: tighten it and ETH falls short of USB_P too.
        b.rules[1] = ml("Bus", 2, 4.0, false);
        let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::MatchedLength).map(|v| v.message).collect();
        assert_eq!(v.len(), 3, "{v:?}");
        assert!(v.iter().any(|m| m.contains("pair USB: net USB_N")), "{v:?}");
        assert!(v.iter().filter(|m| !m.contains("pair ") && m.contains("than USB_P")).count() == 2, "{v:?}");
        let groups = length_groups(&b);
        assert_eq!(groups.iter().filter(|g| g.pair.is_some()).count(), 2, "one skew group per pair");
        assert_eq!(groups.iter().filter(|g| g.pair.is_none()).map(|g| g.nets.len()).sum::<usize>(), 4);
    }
    /// A 4-layer stack with a Dk everywhere: the outer layers are faster than the inner ones.
    fn stack() -> LayerStack {
        let copper = |n, kind| pcb::StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{n}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let core = || pcb::StackLayer { layer: None, name: "Core".into(), kind: StackKind::Dielectric, thickness: 200_000, material: String::new(), dielectric_constant: Some(4.2), ply: None, altium: None };
        LayerStack { layers: vec![copper(0, StackKind::Signal), core(), copper(1, StackKind::Signal), core(), copper(2, StackKind::Plane), core(), copper(3, StackKind::Signal)] }
    }

    /// Altium's keys as the public OAK-D board has them: the 1 mil tolerance is a leftover.
    fn delay_rule(ps: &str, within: bool) -> Rule {
        let mut r = Rule::new(RuleKind::MatchedLengths, "MIPI", 1);
        r.set_scope1("InDifferentialPair('USB')");
        for (k, v) in [("TOLERANCE", "1mil"), ("USEDELAYUNITS", "TRUE"), ("DELAYTOLERANCE", ps), ("CHECKNETSINDIFFPAIR", if within { "TRUE" } else { "FALSE" })] {
            r.set(k, v);
        }
        r
    }

    #[test]
    fn a_rule_in_delay_units_compares_times_not_lengths() {
        for within in [false, true] {
            let mut b = board(delay_rule("1", within));
            b.stack = stack();
            // 0.15 mm apart on one layer: over the leftover 1 mil, but only about 0.9 ps.
            track(&mut b, 0, pt(mm(5.0), mm(10.0)), pt(mm(25.0), mm(10.0)), mm(0.127));
            track(&mut b, 1, pt(mm(5.0), mm(11.0)), pt(mm(24.85), mm(11.0)), mm(0.127));
            assert!(kinds(&b).is_empty(), "{:?}", check(&b));
            // The same lengths, with one net on the slower inner layer.
            let pcb::Kind::Track { layer, .. } = &mut b.items[1].kind else { unreachable!() };
            *layer = Layer::Copper(1);
            let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::MatchedLength).collect();
            assert_eq!(v.len(), 1, "{v:?}");
            assert!(v[0].message.contains("1ps: ") && v[0].message.contains("net USB_P takes") && v[0].message.contains("ps less than USB_N"), "{}", v[0].message);
            // Drawn to its target length, the net is as slow as its partner.
            let group = length_groups(&b).remove(0);
            let net = group.net(NetId(0)).unwrap();
            assert!(group.by_delay && net.tolerance.is_some_and(|t| t > mm(0.15) && t < mm(0.2)), "{net:?}");
            let goal = *net.target.as_ref().unwrap();
            assert!(goal > mm(21.0), "{goal}");
            let pcb::Kind::Track { b: e, .. } = &mut b.items[0].kind else { unreachable!() };
            e.x = mm(5.0) + goal;
            let ps = net_delays(&b, [NetId(0), NetId(1)]).unwrap();
            assert!((ps[0].ps - ps[1].ps).abs() < 0.001 && kinds(&b).is_empty(), "{ps:?}");
        }
    }

    #[test]
    fn equal_tracks_with_a_via_arrive_later_under_a_delay_rule() {
        let row = |n, thickness| pcb::StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{n}"), kind: StackKind::Signal, thickness, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let core = pcb::StackLayer { layer: None, name: "Core".into(), kind: StackKind::Dielectric, thickness: mm(1.5), material: String::new(), dielectric_constant: Some(4.2), ply: None, altium: None };
        let pad_on = |b: &mut Board, net: u32, at: (f64, f64), layer: Layer| {
            add_item(b, net, pcb::Kind::Pad(Pad { name: net.to_string(), at: pt(mm(at.0), mm(at.1)), angle: 0.0, layer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
        };
        let via = pcb::Kind::Via(Via { at: pt(mm(15.0), mm(12.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() });
        for within in [false, true] {
            let mut b = board(delay_rule("1", within));
            b.stack = LayerStack { layers: vec![row(0, 35_000), core.clone(), row(1, 35_000)] };
            pad_on(&mut b, 0, (5.0, 10.0), Layer::Copper(0));
            pad_on(&mut b, 0, (25.0, 10.0), Layer::Copper(0));
            track(&mut b, 0, pt(mm(5.0), mm(10.0)), pt(mm(25.0), mm(10.0)), mm(0.127));
            pad_on(&mut b, 1, (5.0, 12.0), Layer::Copper(0));
            pad_on(&mut b, 1, (25.0, 12.0), Layer::Copper(1));
            track(&mut b, 1, pt(mm(5.0), mm(12.0)), pt(mm(15.0), mm(12.0)), mm(0.127));
            add_item(&mut b, 1, via.clone());
            add_item(&mut b, 1, pcb::Kind::Track { layer: Layer::Copper(1), a: pt(mm(15.0), mm(12.0)), b: pt(mm(25.0), mm(12.0)), width: mm(0.127) });
            let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::MatchedLength).collect();
            assert_eq!(v.len(), 1, "{v:?}");
            assert!(v[0].message.contains("1ps:") && v[0].message.contains("ps less than USB_N"), "{}", v[0].message);
        }
    }

    #[test]
    fn a_rule_in_delay_units_is_not_judged_by_its_leftover_length() {
        let mut b = board(delay_rule("1", false));
        b.stack = stack();
        b.stack.layers[1].dielectric_constant = None;
        track(&mut b, 0, pt(mm(5.0), mm(10.0)), pt(mm(25.0), mm(10.0)), mm(0.127));
        track(&mut b, 1, pt(mm(5.0), mm(11.0)), pt(mm(15.0), mm(11.0)), mm(0.127));
        let v = check(&b);
        assert!(!v.iter().any(|v| v.kind == Kind::MatchedLength), "{v:?}");
        let w: Vec<_> = v.iter().filter(|v| v.kind == Kind::UncheckedScope).collect();
        assert!(w.len() == 1 && w[0].message.contains("has no Dk: set it with pcb.stackup.layer"), "{w:?}");
        assert!(length_groups(&b)[0].nets[0].target.is_err());
    }

    #[test]
    fn grouped_lengths_and_groups_match_the_slow_scan() {
        use crate::length::tests::{fast_way_of, slow_way_of};
        type Group = (String, Option<String>, Vec<(NetId, f64, Point, Id)>);
        let row = |n, kind| pcb::StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{n}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let core = || pcb::StackLayer { layer: None, name: "Core".into(), kind: pcb::StackKind::Dielectric, thickness: mm(1.5), material: String::new(), dielectric_constant: Some(4.2), ply: None, altium: None };
        let stack = pcb::LayerStack { layers: vec![row(0, pcb::StackKind::Signal), core(), row(1, pcb::StackKind::Signal)] };
        let mut matched = Rule::new(RuleKind::MatchedLengths, "Bus", 1);
        matched.set_scope1("All");
        matched.set_values(&RuleValues::MatchedLengths(MatchedLengths { tolerance: Some(Length(mm(0.5))), ..Default::default() }));
        let mut length_rule = Rule::new(RuleKind::Length, "Length", 2);
        length_rule.set_scope1("All");
        length_rule.set("MINLIMIT", coppercraft_rules::format_length(mm(14.0)));
        length_rule.set("MAXLIMIT", coppercraft_rules::format_length(mm(20.0)));
        let mut b = Board { nets: (0..30).map(|i| Net { name: format!("N{i}") }).collect(), rules: vec![matched.clone(), length_rule], stack, ..Default::default() };
        for i in 0..30u32 {
            let y = i as f64 * 20.0;
            let span = 10.0 + (i % 7) as f64;
            match i % 4 {
                0 => {
                    let mid = span / 2.0;
                    pad_at(&mut b, i, (0.0, y));
                    pad_at(&mut b, i, (span, y));
                    trace(&mut b, i, 0, (0.0, y), (mid, y), 0.2);
                    via_at(&mut b, i, (mid, y));
                    trace(&mut b, i, 1, (mid, y), (span, y), 0.2);
                    via_at(&mut b, i, (span, y));
                }
                1 => {
                    let mid = span / 2.0;
                    pad_at(&mut b, i, (0.0, y));
                    pad_at(&mut b, i, (span, y));
                    pad_at(&mut b, i, (mid, y));
                    trace(&mut b, i, 0, (0.0, y), (span, y), 0.2);
                    trace(&mut b, i, 0, (mid, y), (mid, y + 3.0), 0.2);
                    pad_at(&mut b, i, (mid, y + 3.0));
                }
                2 => {
                    pad_at(&mut b, i, (0.0, y));
                    pad_at(&mut b, i, (span, y));
                    trace(&mut b, i, 0, (0.0, y), (0.0, y - 3.0), 0.2);
                    trace(&mut b, i, 0, (0.0, y - 3.0), (span, y - 3.0), 0.2);
                    trace(&mut b, i, 0, (span, y - 3.0), (span, y), 0.2);
                    trace(&mut b, i, 0, (0.0, y), (0.0, y + 3.0), 0.4);
                    trace(&mut b, i, 0, (0.0, y + 3.0), (span, y + 3.0), 0.4);
                    trace(&mut b, i, 0, (span, y + 3.0), (span, y), 0.4);
                }
                _ => {
                    pad_at(&mut b, i, (0.0, y));
                    pad_at(&mut b, i, (span, y));
                    add_item(&mut b, i, pcb::Kind::Arc { layer: Layer::Copper(0), arc: coppercraft_geom::Arc { centre: pt(mm(span / 2.0), mm(y)), radius: mm(span / 2.0), start: 180.0, sweep: 180.0 }, width: mm(0.2) });
                }
            }
        }
        let copper = Copper::of(&b);
        let items = crate::length::NetItems::of(&b);
        let slow_ways: Vec<_> = (0..b.nets.len()).map(|n| slow_way_of(&b, NetId(n as u32))).collect();
        let slow_lens: Vec<f64> = slow_ways.iter().map(|w| w.iter().map(|s| s.2).sum()).collect();
        for n in 0..b.nets.len() {
            let net = NetId(n as u32);
            let fast = fast_way_of(&b, net, &copper, &items);
            assert_eq!(fast, slow_ways[n], "net {net:?}");
            assert_eq!(net_length(&b, net), slow_lens[n].round() as Coord, "net {net:?}");
            let fast_runs: Vec<_> = runs(&items, net).iter().map(run_key).collect();
            let slow_rs: Vec<_> = slow_runs(&b, net).iter().map(run_key).collect();
            assert_eq!(fast_runs, slow_rs, "net {net:?}");
        }
        let rules = effective_rules(&b);
        let cx = Ctx::flatten(&b, &rules);
        let pairs = scoped_pairs(&b);
        let ml_rules = of_kind(&rules, &RuleKind::MatchedLengths);
        let mut slow_groups: Vec<Group> = vec![];
        for n in 0..b.nets.len() {
            let net = NetId(n as u32);
            let rs = slow_runs(&b, net);
            let Some(longest) = rs.iter().max_by(|a, b| a.len.total_cmp(&b.len)) else { continue };
            let info = cx.run_info(&b, longest);
            let pair = pairs.iter().find(|p| p.pos == net || p.neg == net).map(|p| p.name.as_str());
            let q = InPair { info: &info, pair };
            let mut measured = None;
            for within in [true, false] {
                let key = if within { pair } else { None };
                if within && key.is_none() {
                    continue;
                }
                let Some(&rule) = ml_rules.iter().find(|r| within_pair(r) == within && r.applies(&q, None)) else { continue };
                let len = *measured.get_or_insert(slow_lens[n]);
                let entry = (net, len, longest.mid(), longest.id);
                let key = key.map(str::to_string);
                let title = rule.name().to_string();
                match slow_groups.iter_mut().find(|(r, p, _)| *r == title && *p == key) {
                    Some((_, _, list)) => list.push(entry),
                    None => slow_groups.push((title, key, vec![entry])),
                }
            }
        }
        let fast_groups: Vec<_> = cx.length_groups(&b, &pairs, &items).into_iter().map(|(r, p, l)| (r.name().to_string(), p.map(str::to_string), l)).collect();
        assert_eq!(fast_groups, slow_groups);
        let public = length_groups(&b);
        assert_eq!(public.len(), 1);
        let slow_max = slow_groups[0].2.iter().map(|e| e.1).fold(0.0, f64::max);
        assert_eq!(public[0].rule, "Bus");
        for (entry, net) in slow_groups[0].2.iter().zip(&public[0].nets) {
            assert_eq!(net.net, entry.0);
            assert_eq!(net.length, entry.1.round() as Coord);
            assert_eq!(net.target, Ok::<Coord, String>(slow_max.round() as Coord));
        }
        let mut want: Vec<(Kind, String, Point, Vec<ItemRef>)> = vec![];
        let tol = mm(0.5) as f64;
        let tag = label(&matched, &mm_str(mm(0.5)));
        let name = |n: NetId| b.net_name(n).unwrap_or("?").to_string();
        let Some(&(top, top_len, _, _)) = slow_groups[0].2.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else { unreachable!() };
        for &(net, len, at, id) in &slow_groups[0].2 {
            if top_len - len > tol + SLACK {
                let message = format!("{tag}: net {} is {} long, {} shorter than {} ({}); lengthen it to within the tolerance", name(net), mm3(len), mm3(top_len - len), name(top), mm3(top_len));
                want.push((Kind::MatchedLength, message, at, vec![ItemRef::Item(id)]));
            }
        }
        for n in 0..b.nets.len() {
            let net = NetId(n as u32);
            let rs = slow_runs(&b, net);
            let Some(longest) = rs.iter().max_by(|a, b| a.len.total_cmp(&b.len)) else { continue };
            let info = cx.run_info(&b, longest);
            let Some(rule) = applicable(&rules, &RuleKind::Length, &info, None) else { continue };
            let len = slow_lens[n];
            let (min, max) = (rule.length("MINLIMIT").map(|l| l.0 as f64), rule.length("MAXLIMIT").map(|l| l.0 as f64));
            let msg = match (min, max) {
                (Some(lo), _) if lo > 0.0 && len + SLACK < lo => Some(format!("net {} is {} long, {} under the {} minimum; lengthen it", name(net), mm3(len), mm3(lo - len), mm3(lo))),
                (_, Some(hi)) if hi > 0.0 && len > hi + SLACK => Some(format!("net {} is {} long, {} over the {} maximum; shorten it", name(net), mm3(len), mm3(len - hi), mm3(hi))),
                _ => None,
            };
            if let Some(m) = msg {
                want.push((Kind::NetLength, format!("{}: {m}", label(rule, "")), longest.mid(), vec![ItemRef::Item(longest.id)]));
            }
        }
        let got: Vec<_> = check(&b).into_iter().filter(|v| matches!(v.kind, Kind::MatchedLength | Kind::NetLength)).map(|v| (v.kind, v.message, v.at, v.items)).collect();
        assert_eq!(got, want);
    }
}
