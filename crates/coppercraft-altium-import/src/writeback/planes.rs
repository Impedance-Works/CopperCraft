//! The internal planes of a new Altium file. Altium has a plane in negative: the layer is copper
//! but for what is drawn on it, each area of a split plane is a polygon on it, and Altium makes the
//! copper. Here a plane has pours and cutouts instead.

mod filled;

pub use filled::NewPlanes;

use super::{Fresh, Report, copper::Known, fmt_mil, new::norm};
use crate::keepout;
use coppercraft_altium::pcb::{Layer as AL, PcbDoc, Primitive, PropRecord, build, nm_to_units};
use coppercraft_model::Id;
use coppercraft_model::copper::{FIRST_PLANE, set_plane};
use coppercraft_model::geom::{Arc, Coord, Point, Polygon, distance_to_segment};
use coppercraft_model::pcb::{Board, Edge, Item, Kind, Layer, NetId, Pour, PourConnect, RegionKind, StackKind};
use coppercraft_model::rules::{Rule, RuleKind};

/// Altium's name for a plane without a net, and for one with areas on several.
const NO_NET: &str = "(No Net)";
const SEVERAL: &str = "(Multiple Nets)";
/// How many planes Altium has.
const PLANES: u8 = 16;
/// A line round an area whose pour has no clearance to the others.
const LINE: Coord = 254_000;
/// How far a corner can be off for Altium's units and for arcs as short lines.
const NEAR: Coord = 2_000;

/// One plane of the file: what Altium keeps of it out of its layer.
struct Plane {
    /// Altium's number, from 1.
    number: u8,
    net: String,
    pullback: Coord,
    areas: Vec<Area>,
}

struct Area {
    outline: Vec<Point>,
    net: Option<NetId>,
    /// Altium's own, with its lines in the file.
    drawn: bool,
}

pub(super) struct Planes {
    planes: Vec<Plane>,
    outline: Vec<Edge>,
}

/// Make the planes of `b` ready to be written: what cuts them becomes the lines, arcs, fills and
/// regions Altium has for that, and their pours leave the board for [`Planes::finish`]. A plane
/// Altium cannot have becomes a signal layer, with its copper, and is named.
pub(super) fn prepare(b: &mut Board, file: &str, report: &mut Report) -> Planes {
    let mut signal = vec![];
    let mut kept = vec![];
    // Whether the vias of the planes made here, and of no others, join them without a relief.
    let mut solid = None;
    let copper = b.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).count();
    // A plane keeps its own number in Altium, and the others take the free ones.
    let own = |l: &coppercraft_model::pcb::StackLayer| l.altium.or(if let Some(Layer::Plane(k)) = l.layer { k.checked_add(FIRST_PLANE) } else { None }).filter(|id| (FIRST_PLANE..FIRST_PLANE + PLANES).contains(id));
    let mut taken: Vec<u8> = b.stack.layers.iter().filter(|l| l.kind == StackKind::Plane).filter_map(own).collect();
    for place in 0..copper {
        let Some(at) = b.stack.layers.iter().enumerate().filter(|(_, l)| matches!(l.kind, StackKind::Signal | StackKind::Plane)).nth(place).map(|(i, _)| i) else { break };
        let l = &b.stack.layers[at];
        let (StackKind::Plane, Some(layer)) = (l.kind, l.layer) else { continue };
        let id = own(l).or_else(|| (FIRST_PLANE..FIRST_PLANE + PLANES).find(|id| !taken.contains(id)));
        let (drawn, voids) = drawn_on(b, layer, copper);
        let why = if place == 0 || place + 1 == copper {
            Some("it is an outer layer".to_string())
        } else if id.is_none() {
            Some(format!("Altium has {PLANES} planes"))
        } else {
            drawn.map(|what| format!("it has a {what} of copper on it"))
        };
        if let Some(why) = why {
            signal.push(format!("{} ({why})", l.name));
            set_plane(b, place, false);
            continue;
        }
        let Some(id) = id else { continue };
        if voids > 0 {
            report.warnings.push(format!("{file}: {voids} text(s) or object(s) of component footprints on plane {} cut its copper in Altium, as they did in the file they came from, although they are drawn here as copper: move them off the plane if they are to be copper", l.name));
        }
        taken.push(id);
        b.stack.layers[at].altium = Some(id);
        let made = !matches!(layer, Layer::Plane(_));
        let direct = b.items.iter().all(|it| !matches!(&it.kind, Kind::Pour(p) if p.layer == layer && !matches!(p.settings.vias, None | Some(PourConnect::Direct))));
        solid = Some(solid.unwrap_or(true) && made && direct);
        if made {
            // Altium's planes go through keepouts, so what those take from the pours is cut out of the plane.
            let voids = coppercraft_pour::kept_off(b, layer);
            set_plane(b, place, true);
            if let Some(layer) = b.stack.layers[at].layer {
                b.items.extend(voids.into_iter().map(|polygon| Item { id: Id(0), origin: None, net: None, kind: Kind::Region { layer, polygon, kind: RegionKind::Cutout } }.into()));
            }
        }
        kept.push((at, id));
    }
    if !signal.is_empty() {
        report.warnings.push(format!("{file}: {} written as signal layer(s) with their copper poured: an internal plane in Altium is an inner layer, and what is drawn on it cuts the copper", signal.join(", ")));
    }
    if solid == Some(true) && let Some(r) = via_rule(b) {
        report.warnings.push(format!("{file}: the rule {} was added, so that vias join the internal planes directly as they do here: Altium's planes go by their own connect rule", r.name()));
        b.rules.push(r);
    }
    let edge = edge(b);
    let planes = kept.into_iter().filter_map(|(at, id)| plane(b, at, id, &edge, file, report)).collect();
    Planes { planes, outline: b.outline.clone() }
}

/// The rule that has vias join planes directly, put before the others of its kind. A board whose
/// own rules say more than one thing for all of a plane's holes keeps those.
fn via_rule(b: &mut Board) -> Option<Rule> {
    let connect = |r: &Rule| r.kind() == RuleKind::PlaneConnect;
    if b.rules.iter().any(|r| connect(r) && !r.queries().0.is_all()) {
        return None;
    }
    let name = (0..).map(|n| if n == 0 { "PlaneConnect_Vias".to_string() } else { format!("PlaneConnect_Vias_{n}") }).find(|n| b.rules.iter().all(|r| r.name() != n))?;
    for r in b.rules.iter_mut().filter(|r| connect(r)) {
        r.set_priority(r.priority().saturating_add(1));
    }
    let mut r = Rule::new(RuleKind::PlaneConnect, &name, 1);
    r.set_scope1("IsVia");
    r.set("PLANECONNECTSTYLE", "Direct");
    Some(r)
}

/// Copper on plane `layer`, which would cut it in Altium, and how many objects there Altium had as
/// voids. The import makes cutouts of the lines, arcs, fills, regions, texts and footprint copper on
/// an Altium plane, so one that is copper was drawn here or was on a signal layer. An older import
/// left texts and the objects of parts as they are, on a layer that is [`Layer::Plane`] as nothing
/// but Altium's own planes are.
fn drawn_on(b: &Board, layer: Layer, copper: usize) -> (Option<&'static str>, usize) {
    let what = |it: &Item, on: &dyn Fn(Layer) -> Layer| {
        let (l, what) = match &it.kind {
            Kind::Track { layer, .. } => (*layer, "track"),
            Kind::Arc { layer, .. } => (*layer, "arc"),
            Kind::Fill { layer, .. } => (*layer, "fill"),
            Kind::Text(t) => (t.layer, "text"),
            Kind::Region { layer, kind: RegionKind::Copper | RegionKind::Teardrop, .. } => (*layer, "region"),
            _ => return None,
        };
        (on(l) == layer).then_some(what)
    };
    let was_void = |it: &Item| matches!(layer, Layer::Plane(_)) && it.origin.is_some();
    let free = b.items.iter().filter_map(|it| what(it, &|l| l).map(|w| (w, w == "text" && was_void(it))));
    let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().filter_map(move |it| what(it, &|l| c.board_layer(l, copper)).map(|w| (w, was_void(it)))));
    let (voids, copper): (Vec<_>, Vec<_>) = free.chain(parts).partition(|(_, void)| *void);
    (copper.first().map(|(w, _)| *w), voids.len())
}

/// The board's edge as one ring.
fn edge(b: &Board) -> Vec<Point> {
    crate::pcb::edge_points(&b.outline)
}

/// Take the plane on stack layer `at`, Altium's `id`, off the board.
fn plane(b: &mut Board, at: usize, id: u8, edge: &[Point], file: &str, report: &mut Report) -> Option<Plane> {
    let layer = b.stack.layers[at].layer?;
    let from = |it: &Item, stream: &str| it.origin.as_ref().is_some_and(|o| o.stream == stream);
    let pours: Vec<(Item, Pour)> = b.items.iter().filter_map(|it| if let Kind::Pour(p) = &it.kind { (p.layer == layer).then(|| ((**it).clone(), p.clone())) } else { None }).collect();
    b.items.retain(|it| !matches!(&it.kind, Kind::Pour(p) if p.layer == layer));
    // The pour the import makes for all of a plane is no area of it when the file has those.
    let whole = pours.iter().find(|(it, _)| from(it, "Board6"));
    let split = pours.iter().any(|(it, _)| from(it, "Polygons6"));
    let mut areas: Vec<Area> = pours.iter().filter(|(it, _)| !(split && from(it, "Board6"))).map(|(it, p)| Area { outline: p.outline.clone(), net: it.net, drawn: from(it, "Polygons6") }).collect();
    let rules = coppercraft_pour::Settings::from_board(b);
    let pullback = pours.iter().find_map(|(_, p)| p.settings.edge_clearance).unwrap_or(rules.edge_clearance);
    if let ([one], Some((all, _))) = (&mut areas[..], whole) {
        one.net = one.net.or(all.net);
    }
    let shrunk = coppercraft_pour::grown(&Polygon::new(edge.to_vec()), -pullback).into_iter().max_by(|a, b| a.area().total_cmp(&b.area())).map_or_else(|| edge.to_vec(), |p| p.outline);
    // Areas drawn here reach over the edge or stop at it: Altium's stop at the pullback.
    let line = pours.iter().find_map(|(_, p)| p.settings.clearance).unwrap_or(rules.clearance);
    lines(b, layer, &mut areas, &shrunk, if line > 0 { line } else { LINE });
    if areas.is_empty() {
        report.warnings.push(format!("{file}: plane {} has no pour here, and is all copper without a net in Altium: put a pour on it and export again, or give it a net in Altium", b.stack.layers[at].name));
        areas.push(Area { outline: shrunk, net: None, drawn: true });
    }
    let nets: std::collections::BTreeSet<Option<NetId>> = areas.iter().map(|a| a.net).collect();
    let name = |n: NetId| b.nets.get(n.0 as usize).map(|n| n.name.clone());
    let net = match (whole.and_then(|(it, _)| it.net), &nets.iter().collect::<Vec<_>>()[..]) {
        (Some(n), _) => name(n),
        (None, [Some(n)]) => name(*n),
        (None, [None]) => None,
        _ => Some(SEVERAL.into()),
    };
    voids(b, layer, edge, pullback);
    Some(Plane { number: id - FIRST_PLANE + 1, net: net.unwrap_or_else(|| NO_NET.into()), pullback, areas })
}

/// Fit the areas made here to Altium's: one over all of the board is all of the plane, and the
/// others get a line round them. The largest needs none, unless it is alone.
fn lines(b: &mut Board, layer: Layer, areas: &mut [Area], all: &[Point], width: Coord) {
    let covers = |a: &Area| {
        let ring = Polygon::new(a.outline.clone());
        all.iter().all(|&p| ring.contains(p) || near_ring(&a.outline, p) <= NEAR as f64)
    };
    let size = |a: &Area| Polygon::new(a.outline.clone()).area();
    let largest = (0..areas.len()).max_by(|&i, &j| size(&areas[i]).total_cmp(&size(&areas[j])));
    let alone = areas.len() == 1;
    for (i, a) in areas.iter_mut().enumerate().filter(|(_, a)| !a.drawn && a.outline.len() > 2) {
        if covers(a) {
            a.outline = all.to_vec();
        } else if alone || Some(i) != largest {
            for round in coppercraft_pour::grown(&Polygon::new(a.outline.clone()), width / 2) {
                let ring = &round.outline;
                let ends = ring.iter().zip(ring.iter().cycle().skip(1));
                b.items.extend(ends.map(|(&a, &b)| Item { id: Id(0), origin: None, net: None, kind: Kind::Track { layer, a, b, width } }.into()));
            }
        }
    }
}

fn near_ring(ring: &[Point], p: Point) -> f64 {
    ring.iter().zip(ring.iter().cycle().skip(1)).map(|(&a, &b)| distance_to_segment(p, a, b)).fold(f64::INFINITY, f64::min)
}

/// The cutouts of plane `layer` as Altium has them: the line, arc or fill each was, or a polygon cutout,
/// which Altium takes out of a plane too, and which other programs do not take for copper.
/// Those along the board's edge are left out, as [`Planes::finish`] makes them from the edge.
fn voids(b: &mut Board, layer: Layer, edge: &[Point], pullback: Coord) {
    fn one(it: &mut Item, layer: Layer, edge: Option<&[Point]>, pullback: Coord) -> bool {
        let Kind::Region { layer: l, polygon, kind: RegionKind::Cutout } = &it.kind else { return true };
        if *l != layer {
            return true;
        }
        // An arc was read as short lines.
        let stream = it.origin.as_ref().map_or("", |o| if o.stream == "Arcs6" { "Tracks6" } else { o.stream.as_str() });
        let shape = keepout::drawn(stream, layer, polygon, true);
        if let (Some(edge), Some(Kind::Track { a, b, width, .. })) = (edge, &shape)
            && (width - 2 * pullback).abs() <= NEAR
            && [*a, *b].iter().all(|&p| near_ring(edge, p) <= NEAR as f64)
        {
            return false;
        }
        if let Some(kind) = shape {
            it.kind = kind;
        }
        true
    }
    b.items.retain_mut(|it| one(it, layer, Some(edge), pullback));
    for c in &mut b.components {
        c.footprint.items.retain_mut(|it| one(it, layer, None, pullback));
    }
}

impl Planes {
    /// Write what the file has of its planes besides the objects on them: their nets, pullbacks
    /// and areas, and the lines along the board's edge.
    pub fn finish(&self, doc: &mut PcbDoc, known: &Known, file: &str, report: &mut Report) {
        if self.planes.is_empty() {
            return;
        }
        if let Some(r) = doc.board_records_mut().first_mut() {
            for k in 1..=PLANES {
                r.set(&format!("PLANE{k}NETNAME"), self.planes.iter().find(|p| p.number == k).map_or(NO_NET, |p| &p.net));
            }
            for (i, p) in self.planes.iter().enumerate() {
                r.set(&format!("PLANE{}PULLBACK", i + 1), &fmt_mil(nm_to_units(p.pullback)));
                r.set(&format!("PLANE{}PULLBACK.LAYER", i + 1), &format!("PLANE{}", p.number));
            }
        }
        let mut fresh = Fresh::new(doc, known);
        for p in &self.planes {
            for a in p.areas.iter().filter(|a| a.outline.len() > 2) {
                doc.polygons_mut().push(record(p.number, a));
                *report.added.entry("Polygons6".into()).or_default() += 1;
            }
            for e in &self.outline {
                self.pull_back(doc, &mut fresh, p, e, file);
            }
        }
    }

    /// The line along edge `e` that keeps plane `p` back from it. Altium marks those as its own.
    fn pull_back(&self, doc: &mut PcbDoc, fresh: &mut Fresh, p: &Plane, e: &Edge, file: &str) {
        const OWN: [u8; 2] = 0xFFFEu16.to_le_bytes();
        let (u, width) = (nm_to_units, nm_to_units(2 * p.pullback));
        match e {
            Edge::Line { a, b } => {
                let mut t = build::track();
                t.set_layer(AL::Plane(p.number));
                t.set_x1(u(a.x));
                t.set_y1(u(a.y));
                t.set_x2(u(b.x));
                t.set_y2(u(b.y));
                t.set_width(width);
                t.patch(5, &OWN);
                doc.tracks_mut().push(t);
                fresh.give_unique_id(doc, "Tracks6", doc.tracks().len() - 1, file);
            }
            Edge::Arc { arc } => {
                let mut t = build::arc();
                let Arc { centre, radius, start, sweep } = *arc;
                let from = norm(if sweep < 0.0 { start + sweep } else { start });
                t.set_layer(AL::Plane(p.number));
                t.set_cx(u(centre.x));
                t.set_cy(u(centre.y));
                t.set_radius(u(radius));
                t.set_width(width);
                t.set_start_angle(from);
                t.set_end_angle(if arc.is_circle() { from + 360.0 } else { norm(from + sweep.abs()) });
                t.patch(5, &OWN);
                doc.arcs_mut().push(t);
                fresh.give_unique_id(doc, "Arcs6", doc.arcs().len() - 1, file);
            }
        }
    }
}

/// An area of plane `number`. Altium repeats the first corner at the end.
fn record(number: u8, a: &Area) -> PropRecord {
    let mut kv: Vec<(String, String)> = [("SELECTION", "FALSE"), ("LAYER", &format!("PLANE{number}")), ("LOCKED", "FALSE"), ("POLYGONOUTLINE", "FALSE"), ("USERROUTED", "TRUE"), ("KEEPOUT", "FALSE"), ("UNIONINDEX", "0"), ("PRIMITIVELOCK", "TRUE"), ("POLYGONTYPE", "Split Plane")]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .to_vec();
    if let Some(n) = a.net {
        kv.insert(2, ("NET".into(), n.0.to_string()));
    }
    super::corners(&a.outline, &mut kv);
    PropRecord::from_pairs(&kv)
}
