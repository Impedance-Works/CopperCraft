//! Copper added after routing: teardrops where tracks meet pads and vias, stitching vias over a
//! net's pours, and shielding vias beside a net's tracks. Each piece is kept only where it clears
//! other nets, keepouts and the board edge by the distances DRC asks (pours are left out: they
//! are repoured around the new copper afterwards).

use coppercraft_drc::Info;
use coppercraft_drc::world::{Keep, Shape, World, distance};
use coppercraft_geom::{Coord, Point, Polygon, Rect, RectGrid, convex_hull, distance_to_segment, pt};
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, Board, Layer, NetId, PadShape};
use coppercraft_model::rules::{Clearances, ObjectKind};
use std::collections::HashSet;

const CELL: Coord = 1_000_000;

/// Which pads and vias get teardrops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Via,
    /// Through-hole pads.
    Tht,
    /// Surface-mount pads.
    Smd,
}

#[derive(Debug, Clone)]
pub struct TeardropOptions {
    pub objects: Vec<Anchor>,
    /// Only these nets; none means every net.
    pub nets: Option<Vec<NetId>>,
    /// Only at these vias, free pads, components (all their pads) or tracks; none means everywhere.
    pub only: Option<HashSet<Id>>,
    /// Length past the pad edge, as a fraction of the pad's width across the track (Altium's 100%).
    pub length: f64,
    /// Width where the teardrop meets the pad, as a fraction of the pad's width across the track.
    pub width: f64,
}

impl Default for TeardropOptions {
    fn default() -> Self {
        TeardropOptions { objects: vec![Anchor::Via, Anchor::Tht, Anchor::Smd], nets: None, only: None, length: 1.0, width: 1.0 }
    }
}

/// One teardrop: copper of `net` on `layer`.
#[derive(Debug, Clone)]
pub struct Teardrop {
    pub net: NetId,
    pub layer: Layer,
    pub polygon: Polygon,
}

/// Teardrops made, and how many track ends were left without one because it would not clear
/// other copper.
#[derive(Debug, Clone, Default)]
pub struct Teardrops {
    pub drops: Vec<Teardrop>,
    pub blocked: usize,
    /// Whoever waited stopped it before it finished (see [`coppercraft_model::progress`]).
    pub cancelled: bool,
}

/// A pad or via in world coordinates.
struct Spot {
    at: Point,
    net: NetId,
    layers: Vec<usize>,
    angle: f64,
    half: (f64, f64),
    round: bool,
    kind: Anchor,
    /// The via, free pad or component it belongs to.
    owner: Id,
}

impl Spot {
    /// `p` in the spot's own frame.
    fn local(&self, p: (f64, f64)) -> (f64, f64) {
        let (s, c) = (-self.angle.to_radians()).sin_cos();
        (p.0 * c - p.1 * s, p.0 * s + p.1 * c)
    }
    /// A box that holds every point `contains` accepts, with the rounding slack it allows.
    fn bounds(&self) -> Rect {
        let r = if self.round {
            self.half.0
        } else {
            (self.half.0 * self.half.0 + self.half.1 * self.half.1).sqrt()
        };
        Rect::new(self.at, self.at).inflate(r.ceil() as Coord + 2)
    }
    fn contains(&self, p: Point) -> bool {
        let d = ((p.x - self.at.x) as f64, (p.y - self.at.y) as f64);
        if self.round {
            return d.0.hypot(d.1) <= self.half.0 + 1.0;
        }
        let (x, y) = self.local(d);
        x.abs() <= self.half.0 + 1.0 && y.abs() <= self.half.1 + 1.0
    }
    /// Half the pad's extent along unit direction `u`.
    fn support(&self, u: (f64, f64)) -> f64 {
        if self.round {
            return self.half.0;
        }
        let (x, y) = self.local(u);
        self.half.0 * x.abs() + self.half.1 * y.abs()
    }
    /// How far from `e` along unit `u` the pad's edge is.
    fn exit(&self, e: Point, u: (f64, f64)) -> f64 {
        let q = ((e.x - self.at.x) as f64, (e.y - self.at.y) as f64);
        if self.round {
            let b = q.0 * u.0 + q.1 * u.1;
            let c = q.0 * q.0 + q.1 * q.1 - self.half.0 * self.half.0;
            return -b + (b * b - c).max(0.0).sqrt();
        }
        let (q, d) = (self.local(q), self.local(u));
        let mut t = f64::INFINITY;
        for (qi, di, hi) in [(q.0, d.0, self.half.0), (q.1, d.1, self.half.1)] {
            if di.abs() > 1e-9 {
                t = t.min((hi * di.signum() - qi) / di);
            }
        }
        t.max(0.0)
    }
}

fn copper_count(board: &Board) -> usize {
    board.stack.copper_count().max(2)
}

/// A footprint layer as seen on the board, as copper positions (top is 0).
fn positions(l: Layer, mirror: bool, n: usize) -> Vec<usize> {
    match l {
        Layer::MultiLayer => (0..n).collect(),
        Layer::Copper(i) | Layer::Plane(i) => {
            let i = (i as usize).min(n - 1);
            vec![if mirror { n - 1 - i } else { i }]
        }
        _ => vec![],
    }
}

fn spots(board: &Board, w: &World) -> Vec<Spot> {
    let n = copper_count(board);
    let mut out = vec![];
    let mut pad = |p: &pcb::Pad, net: Option<NetId>, pl: Option<coppercraft_geom::Placement>, owner: Id| {
        let Some(net) = p.net.or(net) else { return };
        let layers = positions(p.layer, pl.is_some_and(|x| x.mirror), n);
        if layers.is_empty() {
            return;
        }
        let round = matches!(p.shape, PadShape::Round) && p.size.x == p.size.y;
        let kind = if p.hole.is_some() { Anchor::Tht } else { Anchor::Smd };
        let (at, angle) = pl.map_or((p.at, p.angle), |x| (x.apply(p.at), x.angle(p.angle)));
        out.push(Spot { at, net, layers, angle, half: (p.size.x as f64 / 2.0, p.size.y as f64 / 2.0), round, kind, owner });
    };
    for c in &board.components {
        for i in &c.footprint.items {
            if let pcb::Kind::Pad(p) = &i.kind {
                pad(p, i.net, Some(c.placement.xf()), c.id);
            }
        }
    }
    for i in &board.items {
        if let pcb::Kind::Pad(p) = &i.kind {
            pad(p, i.net, None, i.id);
        }
    }
    for i in &board.items {
        let (pcb::Kind::Via(v), Some(net)) = (&i.kind, i.net) else { continue };
        let (Some(a), Some(b)) = (w.layer_pos(v.from), w.layer_pos(v.to)) else { continue };
        let r = v.diameter as f64 / 2.0;
        out.push(Spot { at: v.at, net, layers: (a.min(b)..=a.max(b)).collect(), angle: 0.0, half: (r, r), round: true, kind: Anchor::Via, owner: i.id });
    }
    out
}

/// Copper already accepted in this run, so new pieces clear each other too.
struct Placed {
    layers: Vec<usize>,
    net: Option<NetId>,
    shape: Shape,
    info: Info,
}

/// Checks new copper against the board as DRC sees it, skipping pours (they are repoured).
pub(crate) struct Fit {
    w: World,
    pours: HashSet<Id>,
    placed: Vec<Placed>,
    /// The board copper by layer, leaving out pours: indexes into `w.objs`.
    copper: Vec<RectGrid>,
    /// The copper placed in this run by layer: indexes into `placed`.
    placed_grid: Vec<RectGrid>,
    keepouts: RectGrid,
    edges: RectGrid,
    /// The widest clearance any rule asks, to look no further.
    reach: Coord,
}

impl Fit {
    fn new(board: &Board) -> Self {
        let pours: HashSet<Id> = board.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pour(_))).map(|i| i.id).collect();
        let w = World::new(board);
        let n = w.layers.len();
        let mut copper: Vec<RectGrid> = (0..n).map(|_| RectGrid::new(CELL)).collect();
        for (i, o) in w.objs.iter().enumerate() {
            if matches!(o.key, coppercraft_drc::ItemRef::Item(id) if pours.contains(&id)) {
                continue;
            }
            if let Some(grid) = copper.get_mut(o.layer) {
                grid.insert(i, o.shape.bbox);
            }
        }
        let keepouts = RectGrid::from_entries(CELL, w.keepouts.iter().enumerate().map(|(i, k)| (i, k.shape.bbox)).collect());
        let edges = RectGrid::from_entries(CELL, w.edges.iter().enumerate().map(|(i, &(a, b))| (i, Rect::new(a, b))).collect());
        let reach = Clearances::of(&w.rules).reach();
        Fit { w, pours, placed: vec![], copper, placed_grid: (0..n).map(|_| RectGrid::new(CELL)).collect(), keepouts, edges, reach }
    }

    /// Whether `shape` of `net` on `layers` clears everything; same-net copper is skipped when
    /// `own_net` is set (a teardrop sits on its own pad and track).
    fn fits(&self, shape: &Shape, info: &Info, net: Option<NetId>, layers: &[usize], own_net: bool) -> bool {
        let ok = |o_net: Option<NetId>, o_shape: &Shape, o_info: &Info| {
            if own_net && net.is_some() && o_net == net {
                return true;
            }
            let gap = self.w.clearance(info, o_info) as f64;
            let far = shape.bbox.inflate(gap.ceil() as Coord + 1);
            !far.intersects(&o_shape.bbox) || distance(shape, o_shape).0 >= gap - 1.0
        };
        let query = shape.bbox.inflate(self.reach + 2);
        for &l in layers {
            let bad = self.copper.get(l).is_some_and(|grid| {
                grid.any_candidate(query, |i, _| {
                    let o = &self.w.objs[i];
                    !ok(o.net, &o.shape, &self.w.infos[o.info])
                })
            });
            if bad {
                return false;
            }
            let bad = self.placed_grid.get(l).is_some_and(|grid| {
                grid.any_candidate(query, |i, _| {
                    let p = &self.placed[i];
                    p.layers.contains(&l) && !ok(p.net, &p.shape, &p.info)
                })
            });
            if bad {
                return false;
            }
        }
        let edge = self.w.edge_clearance(info);
        let need_max = self.reach.max(edge) + 2;
        let keep = shape.bbox.inflate(need_max);
        let bad = self.keepouts.any_candidate(keep, |i, _| {
            let k = &self.w.keepouts[i];
            // One on this net lets it in.
            if !k.layers.iter().any(|l| layers.contains(l)) || !k.keeps_out(info) || net.is_some() && k.net == net {
                return false;
            }
            let need = match k.keep {
                Keep::Out => 0.0,
                Keep::Cutout => edge as f64,
                // With no gap to it, it lets copper cross.
                Keep::Line(i) => match self.w.clearance(info, &self.w.infos[i]) {
                    gap if gap <= 0 => return false,
                    gap => gap as f64 - 1.0,
                },
            };
            k.shape.bbox.inflate(need as Coord + 1).intersects(&shape.bbox) && distance(shape, &k.shape).0 <= need
        });
        if bad {
            return false;
        }
        let edge = edge as f64;
        let query = shape.bbox.inflate(edge as Coord + 2);
        !self.edges.any_candidate(query, |i, _| {
            let (a, b) = self.w.edges[i];
            let e = Shape::capsule(a, b, 0);
            e.bbox.inflate(edge as Coord + 1).intersects(&shape.bbox) && distance(shape, &e).0 < edge - 1.0
        })
    }

    fn place(&mut self, shape: Shape, info: Info, net: Option<NetId>, layers: Vec<usize>) {
        let at = self.placed.len();
        for &l in &layers {
            if let Some(grid) = self.placed_grid.get_mut(l) {
                grid.insert(at, shape.bbox);
            }
        }
        self.placed.push(Placed { layers, net, shape, info });
    }
}

/// Teardrops for every track end that sits on a pad or via of its net, per `o`. A track as wide
/// as 90% of the pad gets none (there is nothing to taper), nor does one too short to hold it.
pub fn teardrops(board: &Board, o: &TeardropOptions) -> Teardrops {
    if !coppercraft_model::progress::report("Finding pads and vias", 0, 0) {
        return Teardrops { cancelled: true, ..Default::default() };
    }
    let mut fit = Fit::new(board);
    let spots = spots(board, &fit.w);
    let mut spot_grid: Vec<RectGrid> = (0..fit.w.layers.len()).map(|_| RectGrid::new(CELL)).collect();
    for (i, s) in spots.iter().enumerate() {
        let b = s.bounds();
        for &l in &s.layers {
            if let Some(grid) = spot_grid.get_mut(l) {
                grid.insert(i, b);
            }
        }
    }
    let mut out = Teardrops::default();
    let tracks: Vec<&pcb::Item> = board.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).map(|i| &**i).collect();
    for (n, &i) in tracks.iter().enumerate() {
        if (n.is_multiple_of(32) || n + 1 == tracks.len()) && !coppercraft_model::progress::report("Placing teardrops", n, tracks.len()) {
            out.cancelled = true;
            break;
        }
        let (pcb::Kind::Track { layer, a, b, width }, Some(net)) = (&i.kind, i.net) else { continue };
        let Some(l) = fit.w.layer_pos(*layer) else { continue };
        if o.nets.as_ref().is_some_and(|ns| !ns.contains(&net)) {
            continue;
        }
        for (e, q) in [(*a, *b), (*b, *a)] {
            let Some(k) = spot_grid.get(l).and_then(|grid| grid.candidates_at(e).filter(|&k| {
                let s = &spots[k];
                s.net == net && s.contains(e)
            }).min()) else { continue };
            let s = &spots[k];
            if !o.objects.contains(&s.kind) || o.only.as_ref().is_some_and(|only| !only.contains(&s.owner) && !only.contains(&i.id)) {
                continue;
            }
            let Some(poly) = drop_shape(s, e, q, *width, o) else { continue };
            let shape = Shape::polygon(vec![poly.clone()]);
            let info = fit.w.info(board, ObjectKind::Region, Some(net), Some(l), None);
            if !fit.fits(&shape, &info, Some(net), &[l], true) {
                out.blocked += 1;
                continue;
            }
            fit.place(shape, info, Some(net), vec![l]);
            out.drops.push(Teardrop { net, layer: fit.w.layers[l], polygon: Polygon::new(poly) });
        }
    }
    if !coppercraft_model::progress::report("Placing teardrops", tracks.len(), tracks.len()) {
        out.cancelled = true;
    }
    out
}

/// The teardrop outline at track end `e` (the track runs on to `q`) on spot `s`.
fn drop_shape(s: &Spot, e: Point, q: Point, width: Coord, o: &TeardropOptions) -> Option<Vec<Point>> {
    let (dx, dy) = ((q.x - e.x) as f64, (q.y - e.y) as f64);
    let len = dx.hypot(dy);
    if len < 1.0 {
        return None;
    }
    let u = (dx / len, dy / len);
    let across = s.support((-u.1, u.0));
    let hw = width as f64 / 2.0;
    if hw >= 0.9 * across {
        return None;
    }
    let exit = s.exit(e, u);
    let r = (o.width.clamp(0.1, 1.0) * across).min(s.support(u)).max(hw * 1.2);
    if r <= hw {
        return None;
    }
    let want = exit + o.length.clamp(0.1, 5.0) * 2.0 * across;
    let tail = want.min(len);
    if tail - exit < 0.5 * across {
        return None;
    }
    let at = |t: f64, side: f64| pt((e.x as f64 + u.0 * t - u.1 * side).round() as Coord, (e.y as f64 + u.1 * t + u.0 * side).round() as Coord);
    let centre = (e.x as f64 + u.0 * (exit - r), e.y as f64 + u.1 * (exit - r));
    let mut pts: Vec<Point> = (0..32).map(|k| {
        let a = k as f64 * std::f64::consts::TAU / 32.0;
        pt((centre.0 + r * a.cos()).round() as Coord, (centre.1 + r * a.sin()).round() as Coord)
    }).collect();
    pts.push(at(tail, hw));
    pts.push(at(tail, -hw));
    let h = convex_hull(pts);
    (h.len() >= 3).then_some(h)
}

/// A via size and the spacing new vias keep from each other.
#[derive(Debug, Clone, Copy)]
pub struct ViaSpec {
    pub diameter: Coord,
    pub hole: Coord,
}

/// The preferred via of `net` from its RoutingVias rule (0.6/0.3 mm without one).
pub fn preferred_via(board: &Board, net: NetId) -> ViaSpec {
    let w = World::new(board);
    let (diameter, hole) = w.preferred_via(&w.info(board, ObjectKind::Via, Some(net), None, None)).unwrap_or((coppercraft_geom::mm(0.6), coppercraft_geom::mm(0.3)));
    ViaSpec { diameter, hole }
}

/// The filled copper of `net`'s pours (or just `pours`), with the layer position of each.
fn fills(board: &Board, w: &World, net: NetId, pours: Option<&[Id]>) -> Vec<(usize, Polygon)> {
    let mut out = vec![];
    for i in &board.items {
        let pcb::Kind::Pour(p) = &i.kind else { continue };
        if p.net.or(i.net) != Some(net) || pours.is_some_and(|ids| !ids.contains(&i.id)) {
            continue;
        }
        let Some(l) = w.layer_pos(p.layer) else { continue };
        out.extend(p.fill.iter().map(|g| (l, g.clone())));
    }
    out
}

/// Whether a disc of radius `r` at `p` lies wholly in the filled polygon.
fn inside(g: &Polygon, p: Point, r: f64) -> bool {
    if !g.contains(p) {
        return false;
    }
    std::iter::once(&g.outline).chain(&g.holes).all(|ring| (0..ring.len()).all(|i| distance_to_segment(p, ring[i], ring[(i + 1) % ring.len()]) >= r))
}

/// Keep the candidate points (in order) where a through via of `net` sits wholly in one of the
/// net's pour fills and clears everything else, at least `spacing` from each other.
fn place_vias(board: &Board, net: NetId, via: ViaSpec, pours: Option<&[Id]>, candidates: impl Iterator<Item = Point>, spacing: Coord) -> Result<Vec<Point>, String> {
    let name = board.net_name(net).unwrap_or("?").to_string();
    let mut fit = Fit::new(board);
    let fills = fills(board, &fit.w, net, pours);
    if fills.is_empty() {
        return Err(format!("{name} has no filled pour to stitch (add one with pcb.pour.add, or repour with pcb.pour.repour), since a stitching via must sit in the net's copper"));
    }
    let n = fit.w.layers.len();
    let all: Vec<usize> = (0..n).collect();
    let info = fit.w.info(board, ObjectKind::Via, Some(net), None, Some(via.hole));
    let r = via.diameter as f64 / 2.0;
    let mut out: Vec<Point> = vec![];
    for p in candidates {
        if out.iter().any(|q| q.distance(p) < spacing as f64) || !fills.iter().any(|(_, g)| inside(g, p, r)) {
            continue;
        }
        let shape = Shape::capsule(p, p, via.diameter);
        if !fit.fits(&shape, &info, Some(net), &all, false) {
            continue;
        }
        let hole = fit.w.via_hole(p, via.hole, &info, Some(net));
        if fit.w.hole_clash(&hole, &fit.w.holes).is_some() {
            continue;
        }
        fit.w.holes.push(hole);
        fit.place(shape, info.clone(), Some(net), all.clone());
        out.push(p);
    }
    Ok(out)
}

/// Where Add Stitching to Net puts vias: a `grid` over the net's pours (or `area` of them).
pub fn stitch(board: &Board, net: NetId, grid: Coord, via: ViaSpec, area: Option<Rect>, pours: Option<&[Id]>) -> Result<Vec<Point>, String> {
    if grid <= via.diameter {
        return Err(format!("a grid of {:.3} mm would put {:.3} mm vias on top of each other (make the grid larger than the via)", coppercraft_geom::to_mm(grid), coppercraft_geom::to_mm(via.diameter)));
    }
    let w = World::new(board);
    let mut bounds: Rect = fills(board, &w, net, pours).iter().flat_map(|(_, g)| g.outline.clone()).collect();
    if let Some(a) = area {
        bounds = Rect { min: pt(bounds.min.x.max(a.min.x), bounds.min.y.max(a.min.y)), max: pt(bounds.max.x.min(a.max.x), bounds.max.y.min(a.max.y)) };
    }
    // Without copper there is no corner to start from: `place_vias` says what to do.
    if bounds.is_empty() { return place_vias(board, net, via, pours, std::iter::empty(), via.diameter) }
    let snap = |v: Coord| v.div_euclid(grid) * grid + if v.rem_euclid(grid) == 0 { 0 } else { grid };
    let (x0, y0) = (snap(bounds.min.x), snap(bounds.min.y));
    let mut pts = vec![];
    let mut y = y0;
    while y <= bounds.max.y {
        let mut x = x0;
        while x <= bounds.max.x {
            pts.push(pt(x, y));
            x += grid;
        }
        y += grid;
    }
    place_vias(board, net, via, pours, pts.into_iter(), via.diameter)
}

/// Where Add Shielding puts vias of `net`: rows each side of the tracks of `nets`, `pitch` apart
/// along them, `offset` from the track centre (default: half the track, the clearance and half
/// the via, plus 50 um).
pub fn shield(board: &Board, net: NetId, nets: &[NetId], pitch: Coord, via: ViaSpec, offset: Option<Coord>) -> Result<Vec<Point>, String> {
    if pitch <= via.diameter {
        return Err(format!("a pitch of {:.3} mm would put {:.3} mm vias on top of each other (make the pitch larger than the via)", coppercraft_geom::to_mm(pitch), coppercraft_geom::to_mm(via.diameter)));
    }
    let w = World::new(board);
    let vinfo = w.info(board, ObjectKind::Via, Some(net), None, Some(via.hole));
    let mut pts = vec![];
    for i in &board.items {
        let (pcb::Kind::Track { layer, a, b, width }, Some(tn)) = (&i.kind, i.net) else { continue };
        if !nets.contains(&tn) {
            continue;
        }
        let tinfo = w.info(board, ObjectKind::Track, Some(tn), w.layer_pos(*layer), None);
        let d = offset.map_or_else(|| *width as f64 / 2.0 + w.clearance(&vinfo, &tinfo) as f64 + via.diameter as f64 / 2.0 + 50_000.0, |o| o as f64);
        let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
        let len = dx.hypot(dy);
        if len < 1.0 {
            continue;
        }
        let u = (dx / len, dy / len);
        let steps = (len / pitch as f64).floor() as usize;
        for k in 0..=steps {
            let t = k as f64 * pitch as f64 + (len - steps as f64 * pitch as f64) / 2.0;
            for side in [d, -d] {
                pts.push(pt((a.x as f64 + u.0 * t - u.1 * side).round() as Coord, (a.y as f64 + u.1 * t + u.0 * side).round() as Coord));
            }
        }
    }
    if pts.is_empty() {
        let names: Vec<&str> = nets.iter().filter_map(|n| board.net_name(*n)).collect();
        return Err(format!("{} has no tracks to shield (route it first)", names.join(", ")));
    }
    place_vias(board, net, via, None, pts.into_iter(), (pitch as f64 * 0.6) as Coord)
}

/// How far a teardrop's tail may be off the track's line or length, in nanometres.
const TAIL_OFF: f64 = 8.0;

/// The tracks, and the pads or vias under their ends, that `t` is a teardrop for.
fn tear_owners(t: &pcb::Item, board: &Board, spots: &[Spot], w: &World) -> Vec<(Id, Id, Anchor)> {
    let (pcb::Kind::Region { layer, polygon, kind: pcb::RegionKind::Teardrop }, Some(net)) = (&t.kind, t.net) else { return vec![] };
    let Some(l) = w.layer_pos(*layer) else { return vec![] };
    let mut out = vec![];
    for i in &board.items {
        let (pcb::Kind::Track { layer: tl, a, b, width }, Some(n)) = (&i.kind, i.net) else { continue };
        if n != net || w.layer_pos(*tl) != Some(l) {
            continue;
        }
        for (e, q) in [(*a, *b), (*b, *a)] {
            let Some(s) = spots.iter().find(|s| s.net == net && s.layers.contains(&l) && s.contains(e)) else { continue };
            if at_tail(polygon, s, e, q, *width) {
                out.push((i.id, s.owner, s.kind));
            }
        }
    }
    out
}

/// Whether `polygon` has the tail `drop_shape` makes for a track of `width` leaving `e` towards `q`:
/// the farthest hull edge is `width` across, square to the track and centred on its line, no
/// further along it than `q`, and the drop reaches from `s` at `e` out to that tail.
fn at_tail(polygon: &Polygon, s: &Spot, e: Point, q: Point, width: Coord) -> bool {
    let (dx, dy) = ((q.x - e.x) as f64, (q.y - e.y) as f64);
    let len = dx.hypot(dy);
    if len < 1.0 || width <= 0 {
        return false;
    }
    let u = (dx / len, dy / len);
    let ring = &polygon.outline;
    if ring.len() < 3 {
        return false;
    }
    let local: Vec<(f64, f64)> = ring.iter().map(|&p| {
        let (x, y) = ((p.x - e.x) as f64, (p.y - e.y) as f64);
        (x * u.0 + y * u.1, x * u.1 - y * u.0)
    }).collect();
    let min = local.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let far = local.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let exit = s.exit(e, u);
    let back = s.exit(e, (-u.0, -u.1));
    if min < -back - TAIL_OFF || min > exit + TAIL_OFF || far < exit - TAIL_OFF || far > len + TAIL_OFF {
        return false;
    }
    let half = width as f64 / 2.0;
    let tail = |p: (f64, f64), side: f64| (p.0 - far).abs() <= TAIL_OFF && (p.1 - side).abs() <= TAIL_OFF;
    local.iter().zip(local.iter().cycle().skip(1)).any(|(a, b)| tail(*a, half) && tail(*b, -half) || tail(*a, -half) && tail(*b, half))
}

/// Whether `polygon` covers a selected via, pad or part pad.
fn near_selected_anchor(board: &Board, polygon: &Polygon, selected: &HashSet<Id>) -> bool {
    board.items.iter().filter(|i| selected.contains(&i.id)).any(|i| match &i.kind {
        pcb::Kind::Via(v) => polygon.contains(v.at),
        pcb::Kind::Pad(p) => polygon.contains(p.at),
        _ => false,
    }) || board.components.iter().filter(|c| selected.contains(&c.id)).any(|c| c.footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Pad(p) if polygon.contains(c.placement.apply(p.at)))))
}

/// Whether `polygon` covers a selected via, track end, pad or part pad.
fn near_selected(board: &Board, polygon: &Polygon, selected: &HashSet<Id>) -> bool {
    board.items.iter().filter(|i| selected.contains(&i.id)).any(|i| matches!(&i.kind, pcb::Kind::Track { a, b, .. } if polygon.contains(*a) || polygon.contains(*b)))
        || near_selected_anchor(board, polygon, selected)
}

/// Whether a selected via, pad or part pad of `net` on `layer` has its centre inside `polygon`.
fn selected_under(spots: &[Spot], polygon: &Polygon, selected: &HashSet<Id>, net: Option<NetId>, layer: Option<usize>) -> bool {
    spots.iter().any(|s| selected.contains(&s.owner) && Some(s.net) == net && layer.is_some_and(|l| s.layers.contains(&l)) && polygon.contains(s.at))
}

/// The teardrops in `board` that an add replaces, or a remove takes away, for `objects`, `nets`
/// and `only` (the selected vias, pads, parts and tracks).
pub fn teardrops_in_scope(board: &Board, objects: &[Anchor], nets: Option<&[NetId]>, only: Option<&HashSet<Id>>) -> Vec<Id> {
    let any = board.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Region { kind: pcb::RegionKind::Teardrop, .. }));
    if !any || objects.is_empty() {
        return vec![];
    }
    let w = World::new(board);
    let spots = spots(board, &w);
    board.items.iter().filter_map(|t| {
        let pcb::Kind::Region { layer, polygon, kind: pcb::RegionKind::Teardrop, .. } = &t.kind else { return None };
        if nets.is_some_and(|ns| t.net.is_none_or(|n| !ns.contains(&n))) {
            return None;
        }
        let owners = tear_owners(t, board, &spots, &w);
        let on = if owners.is_empty() {
            only.is_none_or(|sel| near_selected(board, polygon, sel))
        } else {
            owners.iter().any(|(_, _, kind)| objects.contains(kind))
                && only.is_none_or(|sel| owners.iter().any(|(track, anchor, _)| sel.contains(track) || sel.contains(anchor)) || selected_under(&spots, polygon, sel, t.net, w.layer_pos(*layer)))
        };
        on.then_some(t.id)
    }).collect()
}

/// The teardrops in `board` whose track end or pad/via `gone` removes. A teardrop goes only when
/// every track and pad or via it sits on is in `gone`: one a surviving track still owns stays.
pub fn teardrops_gone(board: &Board, gone: &HashSet<Id>) -> Vec<Id> {
    let any = board.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Region { kind: pcb::RegionKind::Teardrop, .. }));
    let affects = board.items.iter().any(|i| gone.contains(&i.id) && matches!(&i.kind, pcb::Kind::Track { .. } | pcb::Kind::Via(_) | pcb::Kind::Pad(_)))
        || board.components.iter().any(|c| gone.contains(&c.id));
    if !any || !affects {
        return vec![];
    }
    let w = World::new(board);
    let spots = spots(board, &w);
    board.items.iter().filter(|t| matches!(&t.kind, pcb::Kind::Region { kind: pcb::RegionKind::Teardrop, .. }) && {
        let owners = tear_owners(t, board, &spots, &w);
        !owners.is_empty() && owners.iter().all(|(track, anchor, _)| gone.contains(track) || gone.contains(anchor))
    }).map(|t| t.id).collect()
}

/// Vias of `net` (or any net) that only join pours: the ones stitching and shielding place. A via
/// that a track or arc ends on or passes over on its own net, or that sits in a pad of its net
/// (thermal vias), is not one.
pub fn stitching_vias(board: &Board, net: Option<NetId>) -> Vec<Id> {
    let w = World::new(board);
    let mut ends: Vec<(Option<NetId>, Option<usize>, Point, Coord)> = vec![];
    let mut runs: Vec<(NetId, Option<usize>, Point, Point, Coord)> = vec![];
    for i in &board.items {
        let (layer, points, width) = match &i.kind {
            pcb::Kind::Track { layer, a, b, width } => (w.layer_pos(*layer), vec![*a, *b], *width),
            pcb::Kind::Arc { layer, arc, width } => (w.layer_pos(*layer), arc.flatten(10_000), *width),
            _ => continue,
        };
        ends.extend(points.first().into_iter().chain(points.last()).map(|p| (i.net, layer, *p, width)));
        if let Some(net) = i.net {
            runs.extend(points.windows(2).map(|s| (net, layer, s[0], s[1], width)));
        }
    }
    let pads: Vec<Spot> = spots(board, &w).into_iter().filter(|s| s.kind != Anchor::Via).collect();
    let layers = w.layers.len();
    board.items.iter().filter_map(|i| {
        let pcb::Kind::Via(v) = &i.kind else { return None };
        if net.is_some_and(|n| i.net != Some(n)) {
            return None;
        }
        let span = match (w.layer_pos(v.from), w.layer_pos(v.to)) {
            (Some(a), Some(b)) => a.min(b)..=a.max(b),
            _ => 0..=layers.saturating_sub(1),
        };
        let on = |l: Option<usize>| l.is_some_and(|l| span.contains(&l));
        let reach = |w: Coord| (v.diameter + w) as f64 / 2.0;
        let used = ends.iter().any(|(n, l, p, w)| i.net == *n && on(*l) && p.distance(v.at) <= reach(*w))
            || runs.iter().any(|(n, l, a, b, w)| i.net == Some(*n) && on(*l) && distance_to_segment(v.at, *a, *b) <= reach(*w))
            || pads.iter().any(|p| i.net == Some(p.net) && p.layers.iter().any(|&l| span.contains(&l)) && p.contains(v.at));
        (!used).then_some(i.id)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stitching_a_net_without_copper_says_what_to_do() {
        let board = Board { nets: vec![pcb::Net { name: "GND".into() }], ..Default::default() };
        for area in [None, Some(Rect { min: pt(0, 0), max: pt(5_000_000, 5_000_000) })] {
            let e = stitch(&board, NetId(0), 2_540_000, ViaSpec { diameter: 600_000, hole: 300_000 }, area, None).unwrap_err();
            assert!(e.starts_with("GND has no filled pour to stitch"), "{e}");
        }
    }

    #[test]
    fn a_via_teardrop_widens_from_the_track_to_the_via() {
        let s = Spot { at: pt(0, 0), net: NetId(0), layers: vec![0], angle: 0.0, half: (300_000.0, 300_000.0), round: true, kind: Anchor::Via, owner: Id(1) };
        let poly = drop_shape(&s, pt(0, 0), pt(5_000_000, 0), 200_000, &TeardropOptions::default()).unwrap();
        let r: Rect = poly.iter().copied().collect();
        // From the far side of the via to 0.6 mm past its edge, and as wide as the via.
        assert!((r.min.x + 300_000).abs() < 2_000 && (r.max.x - 900_000).abs() < 2_000, "{r:?}");
        assert!((r.max.y - 300_000).abs() < 2_000 && (r.min.y + 300_000).abs() < 2_000, "{r:?}");
    }

    #[test]
    fn a_track_of_another_net_does_not_hide_a_stitching_via() {
        let via = Id(1);
        let board = Board {
            nets: vec![pcb::Net { name: "GND".into() }, pcb::Net { name: "VCC".into() }],
            items: vec![
                pcb::Item { id: via, origin: None, net: Some(NetId(0)), kind: pcb::Kind::Via(pcb::Via { at: pt(0, 0), diameter: 600_000, hole: 300_000, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) }.into(),
                pcb::Item { id: Id(2), origin: None, net: Some(NetId(1)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(200_000, 0), b: pt(5_000_000, 0), width: 250_000 } }.into(),
            ],
            ..Default::default()
        };
        assert_eq!(stitching_vias(&board, Some(NetId(0))), vec![via]);
        // A track of the via's own net ending on it makes it a routed via, not a stitching one.
        let mut own = board.clone();
        own.items[1].net = Some(NetId(0));
        assert!(stitching_vias(&own, Some(NetId(0))).is_empty());
    }

    #[test]
    fn a_track_on_another_layer_does_not_hide_a_blind_stitching_via() {
        let net = NetId(0);
        let stack = [Layer::Copper(0), Layer::Copper(1), Layer::Copper(2), Layer::Copper(3)].into_iter().map(|layer| pcb::StackLayer {
            layer: Some(layer), name: format!("{layer:?}"), kind: pcb::StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None,
        }).collect();
        let mut board = Board { nets: vec![pcb::Net { name: "GND".into() }], stack: pcb::LayerStack { layers: stack }, ..Default::default() };
        let via = Id(1);
        board.items = vec![
            pcb::Item { id: via, origin: None, net: Some(net), kind: pcb::Kind::Via(pcb::Via { at: pt(0, 0), diameter: 600_000, hole: 300_000, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) }.into(),
            pcb::Item { id: Id(2), origin: None, net: Some(net), kind: pcb::Kind::Track { layer: Layer::Copper(3), a: pt(-2_000_000, 0), b: pt(2_000_000, 0), width: 250_000 } }.into(),
        ];
        assert_eq!(stitching_vias(&board, Some(net)), vec![via]);
        board.items[1].kind = pcb::Kind::Track { layer: Layer::Copper(1), a: pt(-2_000_000, 0), b: pt(2_000_000, 0), width: 250_000 };
        assert!(stitching_vias(&board, Some(net)).is_empty());
    }

    #[test]
    fn a_rect_pad_teardrop_starts_at_the_pad_edge() {
        // A 1.5 x 0.6 mm pad, the track leaving its short end along +x.
        let s = Spot { at: pt(0, 0), net: NetId(0), layers: vec![0], angle: 0.0, half: (750_000.0, 300_000.0), round: false, kind: Anchor::Smd, owner: Id(1) };
        let poly = drop_shape(&s, pt(0, 0), pt(5_000_000, 0), 200_000, &TeardropOptions::default()).unwrap();
        let r: Rect = poly.iter().copied().collect();
        assert!((r.min.x - 150_000).abs() < 2_000 && (r.max.x - 1_350_000).abs() < 2_000, "{r:?}");
    }

    #[test]
    fn a_distant_collinear_teardrop_is_not_attributed_to_another_tracks_tail() {
        let net = NetId(0);
        let mut board = Board::new(Id(0), "B");
        board.nets.push(pcb::Net { name: "A".into() });
        let via = |id, x| pcb::Item {
            id: Id(id), origin: None, net: Some(net),
            kind: pcb::Kind::Via(pcb::Via { at: pt(x, 0), diameter: 1_000_000, hole: 400_000, from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }),
        };
        let track = |id, a, b| pcb::Item {
            id: Id(id), origin: None, net: Some(net),
            kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(a, 0), b: pt(b, 0), width: 200_000 },
        };
        let first = Spot { at: pt(0, 0), net, layers: vec![0], angle: 0.0, half: (500_000.0, 500_000.0), round: true, kind: Anchor::Via, owner: Id(1) };
        let polygon = Polygon::new(drop_shape(&first, pt(0, 0), pt(2_000_000, 0), 200_000, &TeardropOptions::default()).unwrap());
        board.items = vec![
            via(1, 0).into(), track(2, 0, 2_000_000).into(), via(3, 10_000_000).into(), track(4, 10_000_000, 12_000_000).into(),
            pcb::Item { id: Id(5), origin: None, net: Some(net), kind: pcb::Kind::Region { layer: Layer::Copper(0), polygon, kind: pcb::RegionKind::Teardrop } }.into(),
            pcb::Item { id: Id(6), origin: None, net: Some(net), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(10_000_000, 0), b: pt(10_000_000, 2_000_000), width: 200_000 } }.into(),
        ];
        let gone: HashSet<Id> = [Id(1), Id(2)].into_iter().collect();
        assert_eq!(teardrops_gone(&board, &gone), vec![Id(5)]);
    }
}
