//! Zones: copper pours with the fill KiCad stored, keepouts and teardrops.

use super::board::Cx;
use super::graphic::{Frame, pts_ring};
use super::layers::{names, takes_in};
use super::own::Spot;
use crate::import::child_text;
use crate::sexpr::Node;
use crate::slit::bridged;
use coppercraft_model::geom::{Arc, Point, Polygon, distance_to_segment, mm, pt, ring_area};
use coppercraft_model::pcb::{Item, KeepOutKinds, KeepOutOwner, KeptOut, Kind, Layer, NetId, Pour, PourConnect, PourSettings, RegionKind};

/// A pour with what of its KiCad zone waits for the others.
struct Zone {
    priority: i64,
    item: Item,
    outline: Polygon,
    smooth: Option<Smooth>,
    /// The width of its thermal spokes and the gap they cross, also where it joins pads directly.
    relief: (i64, i64),
}

/// The pours of a board. The KiCad priorities give their order at the end, and their corners are
/// smoothed then.
#[derive(Default)]
pub(super) struct Pours(Vec<Zone>);

impl Pours {
    /// The sizes of the thermal reliefs of the zones a pad is in, with whether each zone gives its pads one.
    pub fn reliefs(&self, (net, at, layers): &Spot) -> Vec<(bool, (i64, i64))> {
        self.0.iter().filter_map(|z| match &z.item.kind {
            Kind::Pour(p) if p.net.is_some() && p.net == *net && layers.contains(&p.layer) && z.outline.contains(*at) => Some((matches!(p.settings.pads, Some(PourConnect::Relief { .. })), z.relief)),
            _ => None,
        }).collect()
    }

    /// KiCad fills the highest priority first and ours is the lowest order.
    pub fn in_order(self) -> Vec<Item> {
        let mut ranks: Vec<i64> = self.0.iter().map(|z| z.priority).collect();
        ranks.sort_unstable_by(|a, b| b.cmp(a));
        ranks.dedup();
        let on = |z: &Zone| if let Kind::Pour(p) = &z.item.kind { Some((p.layer, p.net?)) } else { None };
        let rings: Vec<Option<Vec<Point>>> = self.0.iter().map(|z| z.smooth.map(|s| {
            // Zones of one net that meet are smoothed as one.
            let beside: Vec<&Polygon> = self.0.iter().filter(|o| !std::ptr::eq(*o, z) && on(z).is_some() && on(o) == on(z)).map(|o| &o.outline).collect();
            bridged(&smoothed(&z.outline, s, |c| beside.iter().any(|o| touches(o, c))))
        })).collect();
        self.0.into_iter().zip(rings).map(|(z, ring)| {
            let mut item = z.item;
            if let Kind::Pour(p) = &mut item.kind {
                p.order = ranks.iter().position(|r| *r == z.priority).unwrap_or(0) as u32;
                p.outline = ring.unwrap_or_else(|| bridged(&z.outline));
            }
            item
        }).collect()
    }
}

fn length(n: &Node, name: &str) -> Option<i64> {
    child_text(n, name).and_then(|v| v.parse().ok()).map(mm)
}

/// The zone's outlines, each with the holes drawn in it.
fn outlines(zone: &Node, at: &impl Fn((f64, f64)) -> Point) -> Vec<Polygon> {
    let mut out: Vec<Polygon> = vec![];
    for mut ring in zone.find_all("polygon").map(|p| pts_ring(p, at)).filter(|r| r.len() >= 3) {
        match out.iter_mut().find(|o| ring.iter().all(|p| o.contains(*p))) {
            Some(o) => {
                // Joined to the outline in one ring, a hole is one only when it runs against it.
                if (ring_area(&ring) > 0.0) == (ring_area(&o.outline) > 0.0) {
                    ring.reverse();
                }
                o.holes.push(ring);
            }
            None => out.push(Polygon::new(ring)),
        }
    }
    out
}

/// How a zone's corners are smoothed: whether they are round, and by how much.
type Smooth = (bool, f64);

fn smoothing(zone: &Node) -> Option<Smooth> {
    let fill = zone.find("fill")?;
    let round = match child_text(fill, "smoothing")? {
        "fillet" => true,
        "chamfer" => false,
        _ => return None,
    };
    length(fill, "radius").filter(|r| *r > 0).map(|r| (round, r as f64))
}

/// Whether `c` is in `o` or on its edge.
fn touches(o: &Polygon, c: Point) -> bool {
    let edge = |r: &Vec<Point>| (0..r.len()).any(|i| distance_to_segment(c, r[i], r[(i + 1) % r.len()]) <= 1_000.0);
    o.contains(c) || edge(&o.outline) || o.holes.iter().any(edge)
}

/// `p` with its corners cut or rounded as KiCad does before it fills: a cut starts `size` from
/// the corner and a round one has that radius, and neither takes more than half of an edge.
/// Corners that point into the copper stay sharp, as copper never leaves the drawn outline, and so
/// do those that are `kept`.
fn smoothed(p: &Polygon, (round, size): Smooth, kept: impl Fn(Point) -> bool) -> Polygon {
    let ring = |r: &Vec<Point>, hole: bool| {
        let mut r = r.clone();
        r.dedup();
        while r.len() > 1 && r.first() == r.last() {
            r.pop();
        }
        let n = r.len();
        let ccw = ring_area(&r) > 0.0;
        let mut out = vec![];
        for i in 0..n {
            let (a, c, b) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
            let (la, lb) = (c.distance(a), c.distance(b));
            let (ua, ub) = (((a.x - c.x) as f64 / la, (a.y - c.y) as f64 / la), ((b.x - c.x) as f64 / lb, (b.y - c.y) as f64 / lb));
            let turn = (ua.0 * ub.1 - ua.1 * ub.0).atan2(ua.0 * ub.0 + ua.1 * ub.1);
            let half = turn.abs() / 2.0;
            // Straight on, or straight back: no corner to smooth.
            if n < 3 || kept(c) || (turn < 0.0) != (ccw != hole) || half.sin() < 1e-6 || half.cos() < 1e-6 {
                out.push(c);
                continue;
            }
            // A corner that is as good as round, as on a circle of many short edges.
            if round && size * (1.0 / half.sin() - 1.0) < 5_000.0 {
                out.push(c);
                continue;
            }
            let back = (if round { size / half.tan() } else { size }).min(la / 2.0).min(lb / 2.0);
            let at = |u: (f64, f64), d: f64| pt(c.x + (u.0 * d).round() as i64, c.y + (u.1 * d).round() as i64);
            out.push(at(ua, back));
            if round {
                let mid = (ua.0 + ub.0, ua.1 + ub.1);
                let long = mid.0.hypot(mid.1);
                let centre = at((mid.0 / long, mid.1 / long), back / half.cos());
                let start = ((c.y as f64 + ua.1 * back - centre.y as f64).atan2(c.x as f64 + ua.0 * back - centre.x as f64)).to_degrees();
                let sweep = (std::f64::consts::PI - turn.abs()).to_degrees() * -turn.signum();
                let arc = Arc { centre, radius: (back * half.tan()).round() as i64, start, sweep }.flatten(5_000);
                out.extend(arc.iter().skip(1).take(arc.len().saturating_sub(2)));
            }
            out.push(at(ub, back));
        }
        out.dedup();
        out
    };
    Polygon { outline: ring(&p.outline, false), holes: p.holes.iter().map(|h| ring(h, true)).collect() }
}

impl Cx<'_> {
    /// The settings of a zone's pour, with the width and gap of its thermal reliefs.
    fn pour_settings(&mut self, zone: &Node, who: &str) -> (PourSettings, (i64, i64)) {
        let fill = zone.find("fill");
        let get = |name: &'static str| fill.and_then(|f| child_text(f, name));
        let size = |name| get(name).and_then(|v| v.parse().ok()).map_or(mm(0.5), mm);
        let (width, air_gap) = (size("thermal_bridge_width"), size("thermal_gap"));
        let relief = PourConnect::Relief { spokes: 4, angle: get("thermal_bridge_angle").and_then(|a| a.parse().ok()).unwrap_or(0.0), width, air_gap };
        let connect = zone.find("connect_pads");
        let pads = match connect.and_then(|c| c.arg(0)) {
            Some("yes") => PourConnect::Direct,
            Some("no") => PourConnect::None,
            Some("thru_hole_only") => {
                self.notes.note("a zone with thermal reliefs on through-hole pads only gets them on every pad when it is poured again", who);
                relief
            }
            _ => relief,
        };
        if get("mode") == Some("hatch") {
            self.notes.note("a hatched zone keeps its stored fill, and becomes solid when it is poured again", who);
        }
        // KiCad leaves out small pieces only where nothing joins them.
        let small = (get("island_removal_mode") == Some("2")).then(|| get("island_area_min").and_then(|v| v.parse::<f64>().ok())).flatten().filter(|a| *a > 0.0);
        if small.is_some() {
            self.notes.note("a zone that removes only small islands also leaves out pieces that small that are joined to its net, when it is poured again", who);
        }
        let settings = PourSettings {
            clearance: connect.and_then(|c| length(c, "clearance")),
            edge_clearance: Some(self.edge_clearance),
            pads: Some(pads),
            vias: Some(PourConnect::Direct),
            min_width: length(zone, "min_thickness"),
            min_island: small.map(|mm2| (mm2 * 1e12).round() as i64),
            remove_dead: false,
        };
        (settings, (width, air_gap))
    }

    /// The fill KiCad stored for `layer`, its slits closed up into holes.
    fn fill(zone: &Node, layer: &str, at: &impl Fn((f64, f64)) -> Point) -> Vec<Polygon> {
        let grow = if child_text(zone, "filled_areas_thickness") == Some("yes") { length(zone, "min_thickness").unwrap_or(0) / 2 } else { 0 };
        zone.find_all("filled_polygon")
            .filter(|f| names(f).first().is_none_or(|l| *l == layer))
            .flat_map(|f| coppercraft_pour::unslit(&pts_ring(f, at)))
            .flat_map(|p| coppercraft_pour::grown(&p, grow))
            .collect()
    }

    /// A zone on the board or in a part (`frame`), whose corners are the board's either way.
    /// Returns what belongs to the part.
    pub fn zone(&mut self, zone: &Node, frame: Option<&Frame>, who: &str) -> Vec<Item> {
        let uuid = child_text(zone, "uuid").unwrap_or("").to_string();
        let at = crate::import::fp;
        let outlines = outlines(zone, &at);
        let list = names(zone);
        let copper: Vec<String> = self.copper.iter().filter(|c| takes_in(&list, c)).cloned().collect();
        let net = self.nets.of(zone);
        let name = child_text(zone, "name").unwrap_or("").to_string();
        let who = if name.is_empty() { net.map_or_else(|| who.to_string(), |n| self.nets.name(n).to_string()) } else { name.clone() };
        if outlines.is_empty() {
            self.notes.note("a zone with no outline is left out", &who);
            return vec![];
        }
        if let Some(k) = zone.find("keepout") {
            let named = child_text(zone, "name").unwrap_or("");
            let exported = if frame.is_none() { self.exported_keepout(zone, k, named, &copper) } else { None };
            let (kind, kinds, net) = match exported {
                Some((net, kinds)) => (RegionKind::KeepOut, kinds, net),
                None => match self.kept_out(zone, k, &who) {
                    Some((kind, kinds)) => (kind, kinds, None),
                    None if frame.is_none() && named.starts_with(crate::pcb::KEEPOUT_AREA_PREFIX) => {
                        self.notes.note("a named keepout area has no matching CopperCraft keepout rule, so it is kept as a keepout for all copper", &who);
                        (RegionKind::KeepOut, vec![], None)
                    }
                    None => return vec![],
                },
            };
            let every = if kind == RegionKind::KeepOut { Layer::KeepOut } else { Layer::MultiLayer };
            let layers = if copper.len() == self.copper.len() { vec![every] } else { copper.iter().filter_map(|c| self.layer(c)).collect() };
            let mut out = vec![];
            for (o, layer) in outlines.iter().flat_map(|o| layers.iter().map(move |l| (o, *l))) {
                let mut polygon = o.clone();
                if let Some(f) = frame {
                    polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|p| *p = f.place.unapply(*p));
                }
                let it = self.item(&uuid, Kind::Region { layer: frame.map_or(layer, |f| f.layer(layer)), polygon, kind }, net);
                if !kinds.is_empty() {
                    // A part's id is not known here: [`Cx::footprint`] names it.
                    let owner = if frame.is_none() { KeepOutOwner::Board } else { KeepOutOwner::Unknown };
                    self.keepouts.push(KeepOutKinds { id: it.id, kinds: kinds.clone(), owner });
                }
                out.push(it);
            }
            if frame.is_none() {
                self.items.append(&mut out);
            }
            return out;
        }
        self.drawn_zone(zone, &list, &uuid, &who);
        if frame.is_some() {
            self.notes.note("a copper zone of a part is a polygon of the board, and does not move with the part", &who);
        }
        let teardrop = zone.find("attr").is_some_and(|a| a.find("teardrop").is_some());
        let (settings, relief) = self.pour_settings(zone, &who);
        let priority = child_text(zone, "priority").and_then(|p| p.parse().ok()).unwrap_or(0);
        let keeps = matches!(zone.find("fill").and_then(|f| child_text(f, "island_removal_mode")), Some("1" | "2"));
        let locked = child_text(zone, "locked") == Some("yes");
        let split = outlines.len() > 1;
        let smooth = smoothing(zone);
        for (oi, o) in outlines.iter().enumerate() {
            for c in &copper {
                let Some(layer) = self.layer(c) else { continue };
                let mut fill = Self::fill(zone, c, &at);
                if split {
                    // Each piece of copper goes with the outline it is in.
                    fill.retain(|f| outlines.iter().position(|o| f.outline.iter().filter(|p| o.contains(**p)).count() * 2 >= f.outline.len()).unwrap_or(0) == oi);
                }
                if teardrop {
                    for polygon in fill {
                        let it = self.item(&uuid, Kind::Region { layer, polygon, kind: RegionKind::Teardrop }, net);
                        if locked {
                            self.locked.push(it.id);
                        }
                        self.items.push(it);
                    }
                    continue;
                }
                if fill.is_empty() && zone.find("filled_polygon").is_none() {
                    self.notes.note("a zone was saved with no fill; pour it (Tools > Polygon Pours > Repour All)", &who);
                }
                let pour = Pour { name: name.clone(), layer, outline: vec![], net, order: 0, remove_islands: !keeps, settings, fill: fill.into(), poured: 0 };
                let it = self.item(&uuid, Kind::Pour(pour), net);
                if locked {
                    self.locked.push(it.id);
                }
                self.pours.0.push(Zone { priority, item: it, outline: o.clone(), smooth, relief });
            }
        }
        vec![]
    }

    /// The fill of a zone on layers that are not copper, which nothing pours here: areas that stay.
    fn drawn_zone(&mut self, zone: &Node, list: &[&str], uuid: &str, who: &str) {
        for name in list.iter().filter(|l| !l.contains('*') && !l.contains('&') && !self.copper.iter().any(|c| c == *l)).map(ToString::to_string).collect::<Vec<_>>() {
            let Some(layer) = (if name == "Edge.Cuts" { None } else { self.layer(&name) }) else {
                self.notes.fab(&format!("a zone on {name} is left out"), who);
                continue;
            };
            self.notes.note("a zone on a layer other than copper is its stored fill, as areas that are not poured again", who);
            for polygon in Self::fill(zone, &name, &crate::import::fp) {
                let it = self.item(uuid, Kind::Region { layer, polygon, kind: RegionKind::Copper }, None);
                self.items.push(it);
            }
        }
    }

    /// A net-specific keepout CopperCraft wrote as a named rule area and a custom rule: the net it
    /// lets in and the kinds it keeps out. Only the exact exporter shape is matched; anything else
    /// falls back to the ordinary KiCad rule area flags.
    fn exported_keepout(&mut self, zone: &Node, k: &Node, name: &str, copper: &[String]) -> Option<(Option<NetId>, Vec<KeptOut>)> {
        let rule = self.keepout_rules.rules.get(name)?.clone();
        let allowed = |what: &str| child_text(k, what) != Some("not_allowed");
        if !["tracks", "vias", "pads", "copperpour"].iter().all(|w| allowed(w)) {
            return None;
        }
        if child_text(zone, "net_name").is_some_and(|n| !n.is_empty()) {
            return None;
        }
        if let Some(n) = zone.find("net").and_then(|x| x.arg(0))
            && n != "0"
            && !n.is_empty()
        {
            return None;
        }
        match &rule.layer {
            Some(l) if !(copper.len() == 1 && copper.first().is_some_and(|c| c == l)) => return None,
            None if copper.len() != self.copper.len() => return None,
            _ => {}
        }
        self.keepout_rules.used.insert(rule.index);
        // KiCad 10 names a net only on its copper, so one with none is known by this rule alone.
        let net = self.nets.named(&rule.net);
        if net.is_none() {
            self.notes.note("a keepout rule names a net that is not on the board, so its keepout covers every net", name);
        }
        Some((net, rule.kinds))
    }

    /// What the rule area `k` of `zone` keeps out: the kind of region, and the kinds of copper
    /// when it is not all of them. None when it keeps out nothing that is checked here.
    fn kept_out(&mut self, zone: &Node, k: &Node, who: &str) -> Option<(RegionKind, Vec<KeptOut>)> {
        let no = |what: &str| child_text(k, what) == Some("not_allowed");
        let pads = [KeptOut::SmdPad, KeptOut::ThroughPad];
        let mut kinds: Vec<KeptOut> = vec![];
        for (what, of) in [("vias", &[KeptOut::Via][..]), ("tracks", &[KeptOut::Track]), ("copperpour", &[KeptOut::Copper]), ("pads", &pads)] {
            if no(what) {
                kinds.extend(of);
            }
        }
        if no("footprints") {
            let what = if kinds.is_empty() { "a rule area that keeps out only footprints is not in this design: it stays where it is in the KiCad files, and a new export leaves it out" } else { "a rule area that keeps out footprints does not keep them out here" };
            self.notes.note(what, who);
        }
        if zone.find("placement").is_some_and(|p| child_text(p, "enabled") == Some("yes")) {
            self.notes.note("a rule area that places a sheet's parts together does not here", who);
        }
        match &kinds[..] {
            [] => None,
            [KeptOut::Copper] => Some((RegionKind::Cutout, vec![])),
            all if all.len() == 5 => Some((RegionKind::KeepOut, vec![])),
            _ => Some((RegionKind::KeepOut, kinds)),
        }
    }
}
