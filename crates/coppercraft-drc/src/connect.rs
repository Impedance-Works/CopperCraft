//! PolygonConnect: a pad or via on a pour's net must join the poured copper the way the rule
//! says. The check reads the stored fill, so it never pours. A relief connect asks for its
//! entries (thermal spokes) of at least the conductor width across the air gap; a pad whose
//! fill has fewer is thermally starved or hard to solder, and Altium reports it. A track, arc,
//! via or region of the net that leaves the pad and reaches the pour or other copper of the net
//! is an entry too, as wide as it is. A hole on an internal plane is measured against its
//! PlaneConnect rule instead, whose relief starts further out, and is starved when less than
//! half its spokes are left, as Altium's planes are. A pad joined only by thermal spokes whose
//! widths together are under its net's Width rule is a ThinSpoke warning.

use super::*;
use coppercraft_model::rules::values::{self, Joins};
use coppercraft_pour::Connect;

/// Samples per spoke width along the ring, enough to see a spoke without sampling forever.
const PER_SPOKE: i64 = 4;
/// Most samples taken around one pad.
const MAX_SAMPLES: i64 = 1440;

/// Sample an offset from the real pad contour at uniform arc-length intervals.
fn ring_points(geo: &Geo, distance: Coord, step: f64) -> (Vec<Point>, f64) {
    if let [(a, b)] = geo.segs.as_slice() && geo.rings.is_empty() && a == b {
        let radius = geo.r + distance as f64;
        let circumference = std::f64::consts::TAU * radius;
        let samples = ((circumference / step).ceil() as i64).clamp(16, MAX_SAMPLES);
        let points = (0..samples).map(|index| {
            let angle = std::f64::consts::TAU * index as f64 / samples as f64;
            pt((a.x as f64 + radius * angle.cos()).round() as Coord, (a.y as f64 + radius * angle.sin()).round() as Coord)
        }).collect();
        return (points, circumference / samples as f64);
    }
    let contour = if let Some(outline) = geo.rings.first() {
        coppercraft_pour::offset_pad_border(outline, distance)
    } else if let [(a, b)] = geo.segs.as_slice() {
        coppercraft_model::outline::capsule(*a, *b, (geo.r.round() as Coord).saturating_add(distance))
    } else {
        return (vec![], 0.0);
    };
    let edges: Vec<_> = contour.iter().copied().zip(contour.iter().copied().cycle().skip(1))
        .filter_map(|(a, b)| (a != b).then(|| (a, b, a.distance(b)))).collect();
    if edges.is_empty() {
        return (vec![], 0.0);
    }
    let perimeter: f64 = edges.iter().map(|&(_, _, length)| length).sum();
    let samples = ((perimeter / step).ceil() as i64).clamp(16, MAX_SAMPLES);
    let step = perimeter / samples as f64;
    let (mut edge, mut travelled) = (0, 0.0);
    let points = (0..samples).map(|index| {
        let target = index as f64 * step;
        while edge + 1 < edges.len() && target >= travelled + edges[edge].2 {
            travelled += edges[edge].2;
            edge += 1;
        }
        let (a, b, length) = edges[edge];
        let fraction = (target - travelled) / length;
        pt((a.x as f64 + (b.x as f64 - a.x as f64) * fraction).round() as Coord,
           (a.y as f64 + (b.y as f64 - a.y as f64) * fraction).round() as Coord)
    }).collect();
    (points, step)
}

/// How many runs of in-fill samples around the closed ring are wide enough to be spokes.
fn spokes_at_least(inside: &[bool], step: f64, width: Coord) -> usize {
    let n = inside.len();
    if n == 0 || !inside.iter().any(|&b| b) || inside.iter().all(|&b| b) {
        return 0;
    }
    let start = (0..n).find(|&i| !inside[i]).unwrap_or(0);
    let (mut good, mut cur) = (0, 0usize);
    for k in 1..=n {
        if inside[(start + k) % n] {
            cur += 1;
        } else {
            if cur as f64 * step >= width as f64 * 0.75 {
                good += 1;
            }
            cur = 0;
        }
    }
    good
}

/// The width of each run of fill around the closed ring, measured where it meets the ring.
/// Empty when the ring is all fill (a direct join) or all air (no join).
fn spoke_widths(ring: &[Point], inside: &[bool], fill: &[Polygon]) -> Vec<Coord> {
    let n = inside.len();
    if n == 0 || !inside.iter().any(|&b| b) || inside.iter().all(|&b| b) {
        return vec![];
    }
    let in_fill = |p: Point| fill.iter().any(|f| f.contains(p));
    let on = |a: Point, b: Point, t: f64| pt((a.x as f64 + (b.x as f64 - a.x as f64) * t).round() as Coord,
                                         (a.y as f64 + (b.y as f64 - a.y as f64) * t).round() as Coord);
    // The boundary between an outside and an inside sample, where the fill starts or ends.
    let edge = |out: Point, within: Point| {
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..20 {
            let mid = (lo + hi) / 2.0;
            if in_fill(on(out, within, mid)) { hi = mid } else { lo = mid }
        }
        on(out, within, hi)
    };
    let start = (0..n).find(|&i| !inside[i]).unwrap_or(0);
    let mut widths = vec![];
    let mut k = 1;
    while k <= n {
        if !inside[(start + k) % n] {
            k += 1;
            continue;
        }
        let first = k;
        while k <= n && inside[(start + k) % n] {
            k += 1;
        }
        let entry = edge(ring[(start + first - 1) % n], ring[(start + first) % n]);
        let exit = edge(ring[(start + k) % n], ring[(start + k - 1) % n]);
        widths.push(entry.distance(exit).round() as Coord);
    }
    widths
}

/// Whether `geo` has copper outside the pad: a track wholly on the pad is no entry.
fn leaves_pad(geo: &Geo, pad: &Geo) -> bool {
    let out = |p: Point| !pad.reaches(p);
    if geo.segs.iter().any(|&(a, b)| out(a) || out(b)) || geo.rings.iter().any(|r| r.iter().any(|&p| out(p))) {
        return true;
    }
    if geo.r > 0.0 {
        for &(a, b) in &geo.segs {
            let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
            let len = dx.hypot(dy);
            let (ux, uy) = if len > 0.0 { (-dy / len, dx / len) } else { (1.0, 0.0) };
            for p in [a, b] {
                for s in [-1.0, 1.0] {
                    let q = pt((p.x as f64 + s * ux * geo.r).round() as Coord, (p.y as f64 + s * uy * geo.r).round() as Coord);
                    if out(q) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// How wide a copper piece counts as: a track's or via's width, a region's narrower side.
fn entry_width(o: &Obj, kind: ObjectKind) -> Coord {
    match kind {
        ObjectKind::Track | ObjectKind::Arc | ObjectKind::Via => (o.geo.r * 2.0).round() as Coord,
        _ => o.geo.bbox.width().min(o.geo.bbox.height()),
    }
}

/// The stretches of a track's or arc's centre line more than `gap` from the pad. None for other shapes.
fn beyond(geo: &Geo, pad: &Geo, gap: f64) -> Option<Geo> {
    if !geo.rings.is_empty() {
        return None;
    }
    let mut out = geo.clone();
    out.segs.clear();
    for &(a, b) in &geo.segs {
        let on = |t: f64| pt(a.x + ((b.x - a.x) as f64 * t).round() as Coord, a.y + ((b.y - a.y) as f64 * t).round() as Coord);
        let away = |t: f64| distance(&Geo::capsule(on(t), on(t), 0), pad).0;
        // The distance to a pad falls and then rises along a line: find where it is least.
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..40 {
            let (m, n) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if away(m) <= away(n) { hi = n } else { lo = m }
        }
        let near = (lo + hi) / 2.0;
        if away(near) > gap {
            out.segs.push((a, b));
            continue;
        }
        for (end, p) in [(0.0, a), (1.0, b)] {
            if away(end) > gap {
                let (mut out_t, mut in_t) = (end, near);
                for _ in 0..40 {
                    let m = (out_t + in_t) / 2.0;
                    if away(m) > gap { out_t = m } else { in_t = m }
                }
                out.segs.push((p, on(out_t)));
            }
        }
    }
    Some(out)
}

impl Ctx<'_> {
    /// Copper of the pad's net that joins it to the pour or other copper of the net besides the
    /// pour's fill: each track, arc, via, fill or region touching the pad that leaves it, and from
    /// which a pad, via or poured copper can be reached without the pad, with the width it has at
    /// the pad. The pour counts only past the relief's air gap, which ends `gap` from the pad: its
    /// spokes run to the middle of the pad, so every track on the pad touches them there.
    fn connecting_widths(&self, pad: &Obj, gap: Coord, margin: Coord) -> HashMap<usize, Coord> {
        let Some(net) = pad.net else { return HashMap::new() };
        let pads: Vec<&Obj> = self.objs.iter().filter(|o| o.owner == pad.owner && o.net == Some(net)).collect();
        let of_net: Vec<&Obj> = self.objs.iter().filter(|o| o.net == Some(net) && o.owner != pad.owner).collect();
        let kind = |o: &Obj| self.infos[o.info].kind;
        let touching = |o: &Obj| {
            let near = o.geo.bbox.inflate(TOUCH as Coord);
            of_net.iter().copied().filter(|q| q.layer == o.layer && near.intersects(&q.geo.bbox) && geom::touches(&o.geo, &q.geo, TOUCH)).collect::<Vec<_>>()
        };
        // What is left of a blocked spoke is no pour.
        let joins = |at: &Obj, q: &Obj| {
            let Some(on_pad) = pads.iter().copied().find(|p| p.layer == at.layer) else { return kind(q) != ObjectKind::Polygon };
            let around = on_pad.geo.bbox.inflate(margin);
            kind(q) != ObjectKind::Polygon || q.layer != at.layer
                || !(around.contains(q.geo.bbox.min) && around.contains(q.geo.bbox.max))
                    && beyond(&at.geo, &on_pad.geo, (gap as f64 - at.geo.r).max(0.0)).is_none_or(|g| !g.segs.is_empty() && geom::touches(&g, &q.geo, TOUCH))
        };
        let mut widths: HashMap<usize, Coord> = HashMap::new();
        for o in &of_net {
            let width = entry_width(o, kind(o));
            let counts = matches!(kind(o), ObjectKind::Track | ObjectKind::Arc | ObjectKind::Fill | ObjectKind::Region | ObjectKind::Via);
            if !counts || widths.contains_key(&o.owner) {
                continue;
            }
            // A way may leave the pad on any layer the pad has copper on.
            let near = o.geo.bbox.inflate(TOUCH as Coord);
            if !pads.iter().any(|p| p.layer == o.layer && near.intersects(&p.geo.bbox) && geom::touches(&o.geo, &p.geo, TOUCH)
                && (kind(o) == ObjectKind::Via || leaves_pad(&o.geo, &p.geo))) {
                continue;
            }
            // A via goes on from any layer. The way ends at the first thing that is no track.
            let mut ways: Vec<&Obj> = of_net.iter().copied().filter(|q| q.owner == o.owner).collect();
            let mut seen = HashSet::from([o.owner]);
            'way: while let Some(at) = ways.pop() {
                for q in touching(at) {
                    if !seen.contains(&q.owner) && joins(at, q) && seen.insert(q.owner) {
                        if !matches!(kind(q), ObjectKind::Track | ObjectKind::Arc) {
                            widths.insert(o.owner, width);
                            break 'way;
                        }
                        ways.push(q);
                    }
                }
            }
        }
        widths
    }

    /// How many entries the pad has, each counted as `spoke_width` wide.
    fn connecting_entries(&self, pad: &Obj, spoke_width: Coord, gap: Coord) -> usize {
        self.connecting_widths(pad, gap, gap + spoke_width).into_values().map(|w| (w / spoke_width.max(1)) as usize).sum()
    }

    /// A warning when `pad` joins the pour `pour` only through thermal `spokes` `conductor_width`
    /// wide, whose total is under the net's Width rule. Another path of the net that makes up the
    /// difference leaves it alone.
    fn thin_spoke(&self, pad: &Obj, pour: &Item, spokes: Coord, conductor_width: Coord, gap: Coord, found: &mut Vec<Violation>) {
        if spokes == 0 {
            return;
        }
        let info = &self.infos[pad.info];
        let Some(rule) = applicable(self.rules, &RuleKind::Width, info, None) else { return };
        let (Some(min), _) = self.width_limits(rule, pad.layer) else { return };
        if spokes.saturating_add(ROUNDING) >= min {
            return;
        }
        let others = self.connecting_widths(pad, gap, gap + conductor_width).into_values().sum::<Coord>();
        if spokes.saturating_add(others).saturating_add(ROUNDING) >= min {
            return;
        }
        let pcb::Kind::Pour(p) = &pour.kind else { return };
        let net = info.net.clone().unwrap_or_default();
        let pour_name = if p.name.is_empty() { pour.id.0.to_string() } else { format!("{:?}", p.name) };
        let message = format!(
            "{}: {} on net {net} joins pour {pour_name} by thermal spokes {:.3} mm wide in total, under {:.3} mm; widen the spokes (RELIEFCONDUCTORWIDTH), use more of them (RELIEFENTRIES), connect the pad solid, or add a track from the pad",
            label(rule, &mm_str(min)), pad.key, to_mm(spokes), to_mm(min)
        );
        let c = pad.geo.core;
        let at = pt((c.min.x + c.max.x) / 2, (c.min.y + c.max.y) / 2);
        found.push(Violation { kind: Kind::ThinSpoke, message, at, items: vec![pad.key.clone(), ItemRef::Item(pour.id)] });
    }

    /// How many of a pad's spoke directions run into another pad of its footprint, or the
    /// `clearance` the pour keeps to it.
    fn spokes_blocked_by_footprint(&self, pad: &Obj, spokes: u8, angle: f64, width: Coord, air_gap: Coord, clearance: impl Fn(&Obj) -> Coord) -> usize {
        let (ItemRef::Pad { designator, .. }, Some(&(at, axis))) = (&pad.key, self.pad_frames.get(&pad.owner)) else { return 0 };
        let siblings: Vec<&Obj> = self.objs.iter().filter(|o| o.is_pad && o.layer == pad.layer && o.owner != pad.owner && o.net != pad.net
            && matches!(&o.key, ItemRef::Pad { designator: d, .. } if d == designator)).collect();
        if siblings.is_empty() {
            return 0;
        }
        let far = ((pad.geo.bbox.width() as f64).hypot(pad.geo.bbox.height() as f64)).max(1.0);
        (0..spokes).filter(|&i| {
            let a = (axis + angle + 360.0 * f64::from(i) / f64::from(spokes)).to_radians();
            let along = |r: f64| pt(at.x + (a.cos() * r).round() as Coord, at.y + (a.sin() * r).round() as Coord);
            // Where the direction leaves the pad.
            let (mut lo, mut hi) = (0.0, far);
            while hi - lo > 1_000.0 {
                let mid = (lo + hi) / 2.0;
                let q = along(mid);
                if distance(&Geo::capsule(q, q, 0), &pad.geo).0 <= 0.0 { lo = mid } else { hi = mid }
            }
            // Half the spoke's width: with less clear than that, less than three quarters of a
            // spoke is left, which is not one.
            let bar = Geo::capsule(at, along(lo + (air_gap + width) as f64), width / 2);
            siblings.iter().any(|o| distance(&bar, &o.geo).0 < clearance(o) as f64)
        }).count()
    }

    /// Pads and vias on a pour's net whose thermal relief has fewer spokes than the rule asks.
    pub(crate) fn polygon_connect(&mut self, board: &Board) {
        if of_kind(self.rules, &RuleKind::PolygonConnect).is_empty() {
            return;
        }
        let base = coppercraft_pour::Settings::from_board(board);
        let mut found = vec![];
        let mut seen: HashSet<(usize, Id)> = HashSet::new();
        for item in &board.items {
            let pcb::Kind::Pour(p) = &item.kind else { continue };
            let (Some(net), false) = (p.net.or(item.net), p.fill.is_empty()) else { continue };
            let Some(pos) = self.copper.pos(p.layer) else { continue };
            let s = base.with_pour(&p.settings);
            let me = self.info(item, None);
            let outline = Polygon::new(p.outline.clone());
            // A hole belongs to the smallest net split of a plane around it: `closer` ones take it.
            let plane = matches!(self.copper.0[pos], Layer::Plane(_));
            let area = outline.area();
            let closer: Vec<Polygon> = board.items.iter().filter_map(|i| match &i.kind {
                pcb::Kind::Pour(q) if plane && i.id != item.id && self.copper.pos(q.layer) == Some(pos) && q.net.or(i.net).is_some() => Some(Polygon::new(q.outline.clone())),
                _ => None,
            }).filter(|q| q.area() < area).collect();
            let bounds = p.fill.iter().fold(Rect::EMPTY, |r, f| r.union(f.bbox()));
            for o in &self.objs {
                let info = &self.infos[o.info];
                if o.layer != pos || o.net != Some(net) || !(o.is_pad || info.kind == ObjectKind::Via) {
                    continue;
                }
                let via = info.kind == ObjectKind::Via;
                let rule = applicable(self.rules, if plane { &RuleKind::PlaneConnect } else { &RuleKind::PolygonConnect }, info, None);
                // The air gap starts at the pad's edge, or this far from the hole's on a plane.
                let (connect, start) = if plane {
                    let Some(relief) = coppercraft_pour::plane_relief(&p.settings, rule, via) else { continue };
                    relief
                } else {
                    let Some(rule) = rule else { continue };
                    let what = if via { Joins::Via } else if info.hole.is_none() { Joins::SmdPad } else { Joins::Pad };
                    (coppercraft_pour::polygon_connection(&s, &p.settings, Some(rule), what), 0)
                };
                let Connect::Relief { spokes, angle, conductor_width, air_gap } = connect else { continue };
                // The rule may be content with fewer spokes than the pour makes, or with none.
                let least = rule.filter(|_| !plane).and_then(|r| values::PolygonConnect::read(r).min_entries).map(|n| n.clamp(0, i64::from(spokes)) as usize);
                let asked = least.unwrap_or(spokes as usize);
                let c = o.geo.core;
                let at = pt((c.min.x + c.max.x) / 2, (c.min.y + c.max.y) / 2);
                if spokes == 0 || closer.iter().any(|q| q.contains(at)) || !seen.insert((o.owner, item.id)) || !bounds.inflate(start + air_gap + conductor_width).intersects(&o.geo.bbox) {
                    continue;
                }
                let step = (conductor_width as f64 / PER_SPOKE as f64).max(1.0);
                let (ring, step) = ring_points(&o.geo, start + air_gap / 2, step);
                // Next to the pour's edge there is no room for the spokes: not this rule's finding.
                if ring.is_empty() || ring.iter().any(|q| !outline.contains(*q)) {
                    continue;
                }
                let inside: Vec<bool> = ring.iter().map(|q| p.fill.iter().any(|f| f.contains(*q))).collect();
                let good = spokes_at_least(&inside, step, conductor_width);
                let spokes_width: Coord = spoke_widths(&ring, &inside, &p.fill).into_iter().sum();
                self.thin_spoke(o, item, spokes_width, conductor_width, start + air_gap, &mut found);
                if good >= asked || plane && 2 * good >= asked || least.is_some() && inside.iter().all(|&b| b) {
                    continue;
                }
                // Such a rule is KiCad's: it leaves a pad the pour does not reach to the check for
                // unrouted nets, and counts the net's tracks and vias on the pad as spokes.
                let routed = |q: &&Obj| q.layer == pos && q.net == o.net && q.owner != o.owner && matches!(self.infos[q.info].kind, ObjectKind::Track | ObjectKind::Arc | ObjectKind::Via)
                    && q.geo.bbox.intersects(&o.geo.bbox) && distance(&q.geo, &o.geo).0 <= 0.0;
                if least.is_some() && (good == 0 || good + self.objs.iter().filter(routed).count() >= asked) {
                    continue;
                }
                let total = good + if least.is_none() { self.connecting_entries(o, conductor_width, start + air_gap) } else { 0 };
                if total >= asked || plane && 2 * total >= asked {
                    continue;
                }
                // A spoke the pad's own footprint is in the way of cannot be had; anything else
                // can be moved. One spoke at least is always asked for. KiCad makes no such allowance.
                let gap = |o: &Obj| s.clearance.max(world::copper_clearance(self.rules, &me, &self.infos[o.info]));
                let blocked = if plane || least.is_some() { 0 } else { self.spokes_blocked_by_footprint(o, spokes, angle, conductor_width, air_gap, gap) };
                if total >= asked.min((spokes as usize).saturating_sub(blocked)).max(1) {
                    continue;
                }
                let net_name = info.net.clone().unwrap_or_default();
                let pour_name = if p.name.is_empty() { item.id.0.to_string() } else { format!("{:?}", p.name) };
                let rule = rule.map_or("PlaneConnect (Altium's default)".to_string(), |r| label(r, ""));
                let message = if inside.iter().all(|&b| b) {
                    format!("{rule}: {} on net {net_name} joins pour {pour_name} directly; the rule asks for {spokes} thermal spokes", o.key)
                } else {
                    format!("{rule}: {} on net {net_name} joins pour {pour_name} with {good} thermal spoke(s) of at least {}, the rule asks for {asked}; move the copper that blocks a spoke, add a track to the pad, connect it solid, or relax the rule's Conductors",
                        o.key, mm_str(conductor_width))
                };
                found.push(Violation { kind: Kind::PolygonConnect, message, at, items: vec![o.key.clone(), ItemRef::Item(item.id)] });
            }
        }
        self.out.extend(found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> Board {
        let c = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
        let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        let mut b = Board { outline, nets: vec![Net { name: "A".into() }, Net { name: "B".into() }], ..Default::default() };
        let ring = vec![pt(mm(2.0), mm(2.0)), pt(mm(18.0), mm(2.0)), pt(mm(18.0), mm(18.0)), pt(mm(2.0), mm(18.0))];
        let pour = Pour { name: "A".into(), layer: Layer::Copper(0), outline: ring, net: Some(NetId(0)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
        b.items.push(Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pour(pour) }.into());
        let pad = Pad { name: "1".into(), at: pt(mm(10.0), mm(10.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        b.items.push(Item { id: Id(2), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pad(pad) }.into());
        b
    }

    fn connects(b: &Board) -> Vec<Violation> {
        check(b).into_iter().filter(|v| v.kind == Kind::PolygonConnect).collect()
    }

    #[test]
    fn rotated_pad_with_only_a_relief_gap_has_no_spokes() {
        let mut b = board();
        let pcb::Kind::Pad(pad) = &mut b.items[1].kind else { unreachable!() };
        pad.shape = PadShape::Rect;
        pad.size = pt(mm(2.0), mm(2.0));
        pad.angle = 45.0;
        let outline = coppercraft_model::outline::oriented_box(pad.at, pad.size.x, pad.size.y, pad.angle);
        let gap = coppercraft_pour::offset_pad_border(&outline, 254_000);
        let pcb::Kind::Pour(pour) = &mut b.items[0].kind else { unreachable!() };
        pour.fill = vec![Polygon { outline: pour.outline.clone(), holes: vec![gap] }].into();
        let violations = connects(&b);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].message.contains("0 thermal spoke(s)"), "{violations:?}");
    }

    #[test]
    fn default_thermal_gap_does_not_follow_board_clearance() {
        let mut b = board();
        let mut clearance = Rule::new(RuleKind::Clearance, "Wide clearance", 1);
        clearance.set("GAP", "1mm");
        b.rules.push(clearance);
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
    }

    #[test]
    fn scoped_component_thermal_overrides_board_wide_direct_connect() {
        let mut b = board();
        let pad = b.items.pop().unwrap();
        b.components.push(pcb::Component { part: Default::default(),
            id: Id(20), origin: None, designator: "R1".into(),
            placement: Default::default(),
            footprint: pcb::Footprint { name: "Custom".into(), items: vec![pad.into_inner()], ..Default::default() },
            params: vec![], unique_id: String::new(), locked: false,
        }.into());
        let mut direct = Rule::new(RuleKind::PolygonConnect, "Default direct", 10);
        direct.set("CONNECTSTYLE", "Direct");
        b.rules.push(direct);
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(connects(&b).is_empty());

        let mut thermal = Rule::new(RuleKind::PolygonConnect, "R1 relief", 1);
        thermal.set_scope1("InComponent('R1')");
        thermal.set("CONNECTSTYLE", "Relief");
        thermal.set("RELIEFENTRIES", "4");
        b.rules.push(thermal);
        assert_eq!(coppercraft_pour::stale(&b), [Id(1)]);
        let violations = connects(&b);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].message.contains("R1 relief") && violations[0].message.contains("directly"));
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
        assert!(coppercraft_pour::stale(&b).is_empty());
    }

    /// A rule can ask for reliefs on through-hole pads and direct joins on SMD pads: each is
    /// checked against its own.
    #[test]
    fn a_pad_is_checked_against_the_values_for_its_kind() {
        for (th, smd, told) in [("Relief", "Direct", 0), ("Direct", "Relief", 1)] {
            let mut b = board();
            let mut r = Rule::new(RuleKind::PolygonConnect, "Apart", 1);
            r.set("CONNECTSTYLE", "Direct");
            b.rules.push(r);
            coppercraft_pour::repour_all(&mut b).unwrap();
            b.rules[0].set("THPAD.CONNECTSTYLE", th);
            b.rules[0].set("SMDPAD.CONNECTSTYLE", smd);
            // The pad is an SMD one, joined directly.
            assert_eq!(connects(&b).len(), told, "{smd}: {:?}", connects(&b));
        }
    }

    #[test]
    fn a_pad_with_all_its_spokes_passes_and_one_with_two_blocked_does_not() {
        let mut b = board();
        assert!(effective_rules(&b).iter().any(|r| r.kind() == RuleKind::PolygonConnect), "a board with a pour has the default rule");
        let mut direct = Rule::new(RuleKind::PolygonConnect, "Direct B", 1);
        direct.set_scope1("InNet('B')");
        direct.set("CONNECTSTYLE", "Direct");
        b.rules.push(direct);
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
        // Tracks of another net just above and below the pad take two of its four spokes.
        for (id, y) in [(3, 10.8), (4, 9.2)] {
            b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(1)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(7.0), mm(y)), b: pt(mm(13.0), mm(y)), width: mm(0.25) } }.into());
        }
        coppercraft_pour::repour_all(&mut b).unwrap();
        let v = connects(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("2 thermal spoke(s)") && v[0].message.contains("asks for 4"), "{}", v[0].message);
        // A direct connect for this pour lets it pass.
        let pcb::Kind::Pour(p) = &mut b.items[0].kind else { unreachable!() };
        p.settings.pads = Some(PourConnect::Direct);
        assert!(connects(&b).is_empty());
    }

    /// A rule with `MINIMUMENTRIES` is KiCad's: tracks on the pad count, and no spoke is no finding.
    #[test]
    fn a_rule_content_with_fewer_spokes_counts_the_tracks_on_the_pad() {
        let mut b = board();
        let mut r = Rule::new(RuleKind::PolygonConnect, "Kept", 1);
        r.set("RELIEFENTRIES", "4");
        r.set("RELIEFCONDUCTORWIDTH", "0.254mm");
        r.set("AIRGAPWIDTH", "0.254mm");
        b.rules.push(r);
        let track = |id, net, a: (f64, f64), z: (f64, f64)| Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(a.0), mm(a.1)), b: pt(mm(z.0), mm(z.1)), width: mm(0.25) } };
        // Tracks of another net take all but the spoke to the right.
        b.items.push(track(3, 1, (7.0, 10.8), (13.0, 10.8)).into());
        b.items.push(track(4, 1, (7.0, 9.2), (13.0, 9.2)).into());
        b.items.push(track(5, 1, (9.2, 9.2), (9.2, 10.8)).into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(connects(&b)[0].message.contains("with 1 thermal"), "{:?}", connects(&b));
        for (least, told) in [("1", 0), ("2", 1)] {
            b.rules[0].set("MINIMUMENTRIES", least);
            assert_eq!(connects(&b).len(), told, "{least}: {:?}", connects(&b));
        }
        b.items.push(track(6, 0, (10.0, 10.0), (10.0, 10.2)).into());
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
        b.items.pop();
        b.items.push(track(6, 1, (10.8, 9.2), (10.8, 10.8)).into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
        b.rules[0].remove("MINIMUMENTRIES");
        assert!(connects(&b)[0].message.contains("with 0 thermal"), "{:?}", connects(&b));
    }

    fn wire(id: u64, net: u32, a: (f64, f64), z: (f64, f64), width: f64) -> Item {
        Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(a.0), mm(a.1)), b: pt(mm(z.0), mm(z.1)), width: mm(width) } }
    }

    /// A track of the net from the pad to the pour is another entry, as wide as it is.
    #[test]
    fn a_track_of_the_net_counts_as_a_spoke_by_its_width() {
        let mut b = board();
        b.items.push(wire(3, 1, (7.0, 10.8), (13.0, 10.8), 0.25).into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        let v = connects(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("3 thermal spoke(s)") && v[0].message.contains("asks for 4"), "{}", v[0].message);
        assert!(v[0].message.contains("Conductors"), "{}", v[0].message);
        b.items.push(wire(4, 0, (10.0, 10.0), (10.0, 7.0), 0.3).into());
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));

        // Two spokes need a track two spokes wide; one thinner than a spoke counts for none.
        let mut b = board();
        for (id, y) in [(3, 10.8), (4, 9.2)] {
            b.items.push(wire(id, 1, (7.0, y), (13.0, y), 0.25).into());
        }
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert_eq!(connects(&b).len(), 1, "{:?}", connects(&b));
        b.items.push(wire(5, 0, (10.0, 10.0), (10.0, 7.0), 0.6).into());
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
        b.items.pop();
        b.items.push(wire(5, 0, (10.0, 10.0), (10.0, 7.0), 0.2).into());
        let v = connects(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("2 thermal spoke(s)"), "{}", v[0].message);
    }

    /// A track that leaves the pad into the gap but reaches no copper is no entry.
    #[test]
    fn a_track_that_ends_in_nothing_is_not_an_entry() {
        let mut b = board();
        b.items.push(wire(3, 1, (7.0, 10.8), (13.0, 10.8), 0.25).into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        b.items.push(wire(4, 0, (10.0, 10.2), (10.0, 10.5), 0.3).into());
        let v = connects(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("3 thermal spoke(s)"), "{}", v[0].message);

        // Nor is one that only reaches what is left of the blocked spoke.
        let mut b = board();
        b.items.push(wire(3, 1, (7.0, 11.05), (13.0, 11.05), 0.25).into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        b.items.push(wire(4, 0, (10.0, 10.0), (10.0, 10.65), 0.3).into());
        let v = connects(&b);
        assert!(v.len() == 1 && v[0].message.contains("3 thermal spoke(s)"), "{v:?}");
        // One that goes on round the blocking track to the pour is.
        b.items.push(wire(5, 0, (10.0, 10.0), (11.5, 8.5), 0.3).into());
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
    }

    /// Turns the pad into part `U1`: pad 1 on the pour's net, and pads of net B at `others`,
    /// 0.4 mm clear of it.
    fn part(b: &mut Board, others: &[(f64, f64)]) {
        let pad = b.items.pop().unwrap();
        let mut items = vec![pad.into_inner()];
        for (k, (x, y)) in others.iter().enumerate() {
            let at = pt(mm(10.0 + x), mm(10.0 + y));
            let pad = Pad { name: (k + 2).to_string(), at, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(1)) };
            items.push(Item { id: Id(3 + k as u64), origin: None, net: Some(NetId(1)), kind: pcb::Kind::Pad(pad) });
        }
        b.components.push(pcb::Component { part: Default::default(),
            id: Id(20), origin: None, designator: "U1".into(),
            placement: Default::default(),
            footprint: pcb::Footprint { name: "Custom".into(), items, ..Default::default() },
            params: vec![], unique_id: String::new(), locked: false,
        }.into());
    }

    #[test]
    fn a_spoke_toward_a_pad_of_the_same_footprint_is_not_asked_for() {
        // A chip part: the other pad is in the way of one spoke.
        let mut b = board();
        part(&mut b, &[(1.4, 0.0)]);
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
        // KiCad asks for its least number of spokes all the same.
        let mut r = Rule::new(RuleKind::PolygonConnect, "Kept", 1);
        r.set("RELIEFENTRIES", "4");
        r.set("MINIMUMENTRIES", "4");
        b.rules.push(r);
        assert!(connects(&b).len() == 1 && connects(&b)[0].message.contains("asks for 4"), "{:?}", connects(&b));
        // The same pad belonging to another part is something the designer can move.
        let mut c = board();
        part(&mut c, &[]);
        let other = Pad { name: "1".into(), at: pt(mm(11.4), mm(10.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(1)) };
        let mut second = (*c.components[0]).clone();
        second.id = Id(30);
        second.designator = "R1".into();
        second.footprint.items = vec![Item { id: Id(31), origin: None, net: Some(NetId(1)), kind: pcb::Kind::Pad(other) }];
        c.components.push(second.into());
        coppercraft_pour::repour_all(&mut c).unwrap();
        let v = connects(&c);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("3 thermal spoke(s)") && v[0].message.contains("asks for 4"), "{}", v[0].message);
    }

    #[test]
    fn a_pad_its_own_footprint_boxes_in_is_still_reported() {
        let mut b = board();
        part(&mut b, &[(1.4, 0.0), (-1.4, 0.0), (0.0, 1.4), (0.0, -1.4)]);
        coppercraft_pour::repour_all(&mut b).unwrap();
        let v = connects(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("0 thermal spoke(s)"), "{}", v[0].message);
    }

    /// The 20 mm board with an internal plane on net A in place of the pour, and the pad a plated
    /// through hole of 1 mm.
    fn plane() -> Board {
        use coppercraft_model::pcb::{Hole, LayerStack, StackKind, StackLayer};
        let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let mut b = board();
        b.stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Copper(2), StackKind::Signal)] };
        let pcb::Kind::Pour(p) = &mut b.items[0].kind else { unreachable!() };
        p.layer = Layer::Plane(0);
        let pcb::Kind::Pad(p) = &mut b.items[1].kind else { unreachable!() };
        (p.layer, p.size, p.hole) = (Layer::MultiLayer, pt(mm(1.8), mm(1.8)), Some(Hole { diameter: mm(1.0), slot: None, plated: true }));
        b
    }

    fn via(b: &mut Board, id: u64, net: u32, x: f64, y: f64) {
        let v = Via { at: pt(mm(x), mm(y)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(2), mask: Default::default() };
        b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Via(v) }.into());
    }

    /// An internal plane's relief starts 20 mil from the hole (PlaneConnect), not at the pad's
    /// edge where a polygon's does (#817).
    #[test]
    fn a_hole_relieved_on_an_internal_plane_passes() {
        for (layer, expansion) in [(Layer::Plane(0), None), (Layer::Copper(1), None), (Layer::Plane(0), Some("10mil"))] {
            let mut b = plane();
            let pcb::Kind::Pour(p) = &mut b.items[0].kind else { unreachable!() };
            p.layer = layer;
            via(&mut b, 3, 0, 5.0, 5.0);
            if let Some(e) = expansion {
                let mut r = Rule::new(RuleKind::PlaneConnect, "Tight", 1);
                r.set("PLANECONNECTSTYLE", "Relief");
                r.set("RELIEFEXPANSION", e);
                b.rules.push(r);
            }
            coppercraft_pour::repour_all(&mut b).unwrap();
            assert!(connects(&b).is_empty(), "{layer:?} {expansion:?}: {:?}", connects(&b));
        }
    }

    /// Antipads of another net on a relief's spokes starve it. Like Altium, a plane is reported
    /// when less than half of what the rule asks is left.
    #[test]
    fn a_starved_relief_on_a_plane_is_reported() {
        for (cut, told) in [(2, None), (3, Some("1 thermal spoke(s)")), (4, Some("0 thermal spoke(s)"))] {
            let mut b = plane();
            for (k, (x, y)) in [(1.0, 1.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0)].into_iter().take(cut).enumerate() {
                via(&mut b, 3 + k as u64, 1, 10.0 + x, 10.0 + y);
            }
            coppercraft_pour::repour_all(&mut b).unwrap();
            let v = connects(&b);
            assert_eq!(v.len(), usize::from(told.is_some()), "{cut} cut: {v:?}");
            assert!(told.is_none_or(|t| v[0].message.contains(t)), "{cut} cut: {v:?}");
            // Joined directly, there are no spokes to ask for.
            let mut r = Rule::new(RuleKind::PlaneConnect, "Direct", 1);
            r.set("PLANECONNECTSTYLE", "Direct");
            b.rules.push(r);
            coppercraft_pour::repour_all(&mut b).unwrap();
            assert!(connects(&b).is_empty(), "{cut} cut, direct: {:?}", connects(&b));
        }
    }

    /// A hole inside a split of another net does not join the plane around the split, so nothing
    /// is asked of a relief there.
    #[test]
    fn a_hole_in_a_split_of_another_net_is_not_a_starved_relief() {
        let mut b = plane();
        let mut split = (*b.items[0]).clone();
        split.id = Id(9);
        let pcb::Kind::Pour(p) = &mut split.kind else { unreachable!() };
        (p.net, p.outline) = (Some(NetId(1)), vec![pt(mm(6.0), mm(6.0)), pt(mm(14.0), mm(6.0)), pt(mm(14.0), mm(14.0)), pt(mm(6.0), mm(14.0))]);
        split.net = Some(NetId(1));
        b.items.push(split.into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
    }

    /// A smaller split of the plane's own net takes its area and the hole with it, so the plane
    /// around it does not get a starved relief reported for a hole the split fills.
    #[test]
    fn a_hole_in_a_split_of_the_planes_own_net_is_not_a_starved_relief() {
        let mut b = plane();
        let mut split = (*b.items[0]).clone();
        split.id = Id(9);
        let pcb::Kind::Pour(p) = &mut split.kind else { unreachable!() };
        (p.net, p.outline) = (Some(NetId(0)), vec![pt(mm(6.0), mm(6.0)), pt(mm(14.0), mm(6.0)), pt(mm(14.0), mm(14.0)), pt(mm(6.0), mm(14.0))]);
        split.net = Some(NetId(0));
        b.items.push(split.into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(connects(&b).is_empty(), "{:?}", connects(&b));
    }

    #[test]
    fn a_starved_relief_names_its_net_once() {
        let mut b = board();
        b.nets[0].name = "GND".into();
        let pcb::Kind::Pad(pad) = &mut b.items[1].kind else { unreachable!() };
        pad.shape = PadShape::Rect;
        pad.size = pt(mm(2.0), mm(2.0));
        pad.angle = 45.0;
        let outline = coppercraft_model::outline::oriented_box(pad.at, pad.size.x, pad.size.y, pad.angle);
        let gap = coppercraft_pour::offset_pad_border(&outline, 254_000);
        let pcb::Kind::Pour(pour) = &mut b.items[0].kind else { unreachable!() };
        pour.fill = vec![Polygon { outline: pour.outline.clone(), holes: vec![gap] }].into();
        let v = connects(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        let msg = &v[0].message;
        assert!(msg.contains("on net GND") && !msg.contains("net GND on GND"), "{msg}");
        assert_eq!(msg.matches("GND").count(), 1, "{msg}");
    }

    fn thin(b: &Board) -> Vec<Violation> {
        check(b).into_iter().filter(|v| v.kind == Kind::ThinSpoke).collect()
    }

    #[test]
    fn a_pad_joined_only_by_spokes_thinner_than_its_width_rule_is_reported() {
        let mut b = board();
        b.nets[0].name = "PWR".into();
        part(&mut b, &[]);
        let mut r = Rule::new(RuleKind::Width, "Power width", 1);
        r.set_scope1("InNet('PWR')");
        r.set("MINLIMIT", "2mm");
        b.rules.push(r);
        coppercraft_pour::repour_all(&mut b).unwrap();
        let v = thin(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].kind.severity(), "warning");
        assert_eq!(v[0].items, vec![ItemRef::Pad { designator: "U1".into(), pad: "1".into() }, ItemRef::Item(Id(1))]);
        let msg = &v[0].message;
        assert!(msg.contains("Power width") && msg.contains("U1.1") && msg.contains("on net PWR") && msg.contains("pour \"A\"") && msg.contains("RELIEFCONDUCTORWIDTH") && msg.contains("add a track"), "{msg}");
    }

    #[test]
    fn spokes_that_meet_the_width_rule_are_not_reported() {
        let mut b = board();
        let mut r = Rule::new(RuleKind::Width, "Power width", 1);
        r.set("MINLIMIT", "1.016mm");
        b.rules.push(r);
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(thin(&b).is_empty(), "{:?}", thin(&b));
        // A width rule for another net leaves this one alone.
        let mut other = board();
        let mut r = Rule::new(RuleKind::Width, "Other width", 1);
        r.set_scope1("InNet('B')");
        r.set("MINLIMIT", "2mm");
        other.rules.push(r);
        coppercraft_pour::repour_all(&mut other).unwrap();
        assert!(thin(&other).is_empty(), "{:?}", thin(&other));
    }

    #[test]
    fn another_path_that_meets_the_width_rule_silences_thin_spokes() {
        let track = |width: f64| Item { id: Id(3), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(10.0), mm(10.0)), b: pt(mm(10.0), mm(7.0)), width: mm(width) } };
        let mut b = board();
        let mut r = Rule::new(RuleKind::Width, "Power width", 1);
        r.set("MINLIMIT", "2mm");
        b.rules.push(r);
        b.items.push(track(2.0).into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(thin(&b).is_empty(), "{:?}", thin(&b));
        // A narrower parallel track still leaves the total under the rule.
        let mut b = board();
        let mut r = Rule::new(RuleKind::Width, "Power width", 1);
        r.set("MINLIMIT", "2mm");
        b.rules.push(r);
        b.items.push(track(0.5).into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert_eq!(thin(&b).len(), 1, "{:?}", thin(&b));
    }

    #[test]
    fn a_path_on_another_layer_from_a_through_pad_silences_thin_spokes() {
        let mut b = board();
        b.nets[0].name = "GND".into();
        let pcb::Kind::Pad(p) = &mut b.items[1].kind else { unreachable!() };
        p.layer = Layer::MultiLayer;
        let mut r = Rule::new(RuleKind::Width, "Power width", 1);
        r.set("MINLIMIT", "2mm");
        b.rules.push(r);
        b.items.push(Item { id: Id(3), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Track { layer: Layer::Copper(1), a: pt(mm(10.0), mm(10.0)), b: pt(mm(10.0), mm(15.0)), width: mm(2.0) } }.into());
        b.items.push(Item { id: Id(4), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Via(Via { at: pt(mm(10.0), mm(15.0)), diameter: mm(1.0), hole: mm(0.5), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) }.into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(thin(&b).is_empty(), "{:?}", thin(&b));
    }

    #[test]
    fn spokes_trimmed_below_the_width_rule_are_reported_at_their_real_width() {
        let mut b = board();
        let mut r = Rule::new(RuleKind::PolygonConnect, "Thin spokes", 1);
        r.set("RELIEFCONDUCTORWIDTH", "0.2mm");
        b.rules.push(r);
        let mut w = Rule::new(RuleKind::Width, "Power width", 1);
        w.set("MINLIMIT", "0.9mm");
        b.rules.push(w);
        coppercraft_pour::repour_all(&mut b).unwrap();
        // The fill now has 0.20 mm spokes; a wider nominal width must not hide them.
        b.rules[0].set("RELIEFCONDUCTORWIDTH", "0.4mm");
        let v = thin(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("thermal spokes") && v[0].message.contains("under 0.900 mm"), "{}", v[0].message);
    }
}
