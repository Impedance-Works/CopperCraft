//! KiCad's Gerbers of a board file compared with ours.

use super::common::{out_text, run};
use super::raster::{DifferenceCounts, Raster, copper_keys, differing, layers, raster};
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::sexpr::Node;
use coppercraft_model::geom::{Arc, Point, Polygon, Rect, RectGrid, distance_to_segment, pt};
use coppercraft_model::pcb::{Board, Edge, Kind, Layer, RuleKind, StackKind};
use coppercraft_shapes::{Copper, Drill, Place, drills};
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::path::Path;

/// How many times wider than high KiCad sets the letters of each text in an outline font. Our texts
/// have a height and no width, so ours are not wider for it.
fn wide_texts(n: &Node, out: &mut HashMap<String, f64>) {
    let text = match n.head() {
        Some("gr_text") => n.arg(0),
        Some("fp_text" | "property") => n.arg(1),
        _ => None,
    };
    let size = n.find("effects").and_then(|e| e.find("font")).filter(|f| f.find("face").is_some()).and_then(|f| f.find("size"));
    let num = |s: &Node, i| s.arg(i).and_then(|v| v.parse::<f64>().ok());
    if let (Some(text), Some(Some(high)), Some(Some(wide))) = (text, size.map(|s| num(s, 0)), size.map(|s| num(s, 1))) {
        for line in text.split('\n') {
            let most = out.entry(line.to_string()).or_insert(1.0);
            *most = most.max(wide / high);
        }
    }
    if let Node::List(all) = n {
        all.iter().for_each(|c| wide_texts(c, out));
    }
}

/// The boxes of the texts on each layer that is plotted, with room for KiCad's letters, whose shapes
/// and widths are not ours, and for those `wide_texts` finds, what KiCad's size adds along the text.
/// Where texts stand has a test of its own.
fn texts(board: &Board, wide: &HashMap<String, f64>) -> Vec<(Layer, Polygon)> {
    let free = board.items.iter().map(|i| (&**i, Place::FREE));
    let parts = board.components.iter().flat_map(|c| c.footprint.items.iter().map(move |i| (i, Place::of(c))));
    free.chain(parts).filter_map(|(i, place)| {
        let Kind::Text(t) = &i.kind else { return None };
        let layer = if place.mirror() { t.layer.other_side(board.flip()) } else { t.layer };
        let t = place.text(t);
        let w = coppercraft_model::stroke_font::width(&t.text, t.height);
        let more = (w as f64 * (wide.get(&t.text).unwrap_or(&1.0) - 1.0)) as i64;
        let (x0, x1) = (-t.height - w / 2 - more, w + w / 2 + t.height + more);
        let side = if t.mirror { -1 } else { 1 };
        let ring = [(x0, -t.height), (x1, -t.height), (x1, 2 * t.height), (x0, 2 * t.height)];
        Some((layer, Polygon::new(ring.iter().map(|(x, y)| t.at + pt(side * x, *y).rotated(t.angle)).collect())))
    }).collect()
}

/// Whether `p` is in a text's box on the layer the file called `what` is of.
fn in_text(texts: &[(Layer, Polygon)], what: &str, p: Point) -> bool {
    texts.iter().any(|(l, ring)| {
        let on = match *l {
            Layer::TopOverlay => "Legend Top",
            Layer::BottomOverlay => "Legend Bottom",
            Layer::TopSolder => "Mask Top",
            Layer::BottomSolder => "Mask Bottom",
            Layer::Copper(0) => "Copper Top",
            Layer::Copper(_) => "Copper",
            Layer::OUTLINE_MARKS => "Profile",
            _ => return false,
        };
        what.starts_with(on) && ring.contains(p)
    })
}

/// How wide the strip along the board's outline and cutouts is in which a difference is on the
/// edge: 0.15 mm.
const BOUNDARY_STRIP: f64 = 150_000.0;

fn arc_at(arc: &Arc, i: u32) -> Point {
    Point::polar(arc.centre, arc.radius, arc.start + arc.sweep * f64::from(i) / 72.0)
}

fn edge_near(e: &Edge, p: Point) -> bool {
    let near = |a, b| distance_to_segment(p, a, b) <= BOUNDARY_STRIP;
    match e {
        Edge::Line { a, b } => near(*a, *b),
        Edge::Arc { arc } => (0..72).any(|i| near(arc_at(arc, i), arc_at(arc, i + 1))),
    }
}

/// Whether `p` is on the board's edge itself or that of a cutout. A text's box hides no difference
/// there, so an edge lost under a mark in the profile is still seen.
fn on_edge(board: &Board, p: Point) -> bool {
    board.outline.iter().chain(board.cutouts.iter().flatten()).any(|e| edge_near(e, p))
}

/// How far from a via or pad drill hole's edge a missing plane pixel is still near its clearance:
/// 0.8 mm, enough for Altium's plane clearance and relief defaults.
const DRILL_STRIP: f64 = 800_000.0;

fn drill_near(h: &Drill, p: Point) -> bool {
    let (a, b) = h.slot.unwrap_or((h.at, h.at));
    distance_to_segment(p, a, b) <= h.dia as f64 / 2.0 + DRILL_STRIP
}

/// Whether `p` is near a via or pad drill hole of `board`: a round hole is a disc, a slot a capsule.
fn near_drill(holes: &[Drill], p: Point) -> bool {
    holes.iter().any(|h| drill_near(h, p))
}

const DRILL_CELL: i64 = 1_000_000;
const EDGE_CELL: i64 = 5_000_000;

/// Pre-binned drill and edge candidates, so classifying a missing pixel does not scan every hole
/// and edge of a large board.
struct Causes<'a> {
    holes: &'a [Drill],
    drills: RectGrid,
    edges: Vec<&'a Edge>,
    boundary: RectGrid,
}

impl<'a> Causes<'a> {
    fn of(board: &'a Board, holes: &'a [Drill]) -> Self {
        let drills = RectGrid::from_entries(
            DRILL_CELL,
            holes.iter().enumerate().map(|(i, h)| {
                let (a, b) = h.slot.unwrap_or((h.at, h.at));
                (i, Rect::new(a, b).inflate((h.dia as f64 / 2.0 + DRILL_STRIP).ceil() as i64))
            }).collect(),
        );
        let edges: Vec<&Edge> = board.outline.iter().chain(board.cutouts.iter().flatten()).collect();
        let boundary = RectGrid::from_entries(
            EDGE_CELL,
            edges.iter().enumerate().map(|(i, e)| {
                let bounds = match e {
                    Edge::Line { a, b } => Rect::new(*a, *b),
                    Edge::Arc { arc } => (0..=72).map(|k| arc_at(arc, k)).collect(),
                };
                (i, bounds.inflate(BOUNDARY_STRIP.ceil() as i64))
            }).collect(),
        );
        Causes { holes, drills, edges, boundary }
    }

    fn near_drill(&self, p: Point) -> bool {
        self.drills.candidates_at(p).any(|i| drill_near(&self.holes[i], p))
    }

    fn on_edge(&self, p: Point) -> bool {
        self.boundary.candidates_at(p).any(|i| edge_near(self.edges[i], p))
    }

    fn missing(&self, at: &[(Point, bool)]) -> MissingPlane {
        count_missing(at, |p| self.near_drill(p), |p| self.on_edge(p))
    }

    /// Missing pixels by cause for a layer of `kind`. Only plane layers have causes, and there they
    /// total every missing pixel in `counts`; other layers can differ too and keep no plane causes.
    fn missing_for(&self, kind: Option<CopperKind>, at: &[(Point, bool)], counts: DifferenceCounts) -> MissingPlane {
        if kind != Some(CopperKind::Plane) {
            return MissingPlane::default();
        }
        let missing = self.missing(at);
        debug_assert_eq!(missing.total(), counts.missing);
        missing
    }
}

/// Missing plane pixels by likely cause: near a via or pad drill hole, on the board's outer
/// perimeter or a cutout, or elsewhere in its interior. A pixel near both a hole and the edge is
/// counted as a drill; every missing pixel is in exactly one category, as in [`Apart::missing`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MissingPlane {
    pub drill: usize,
    pub edge: usize,
    pub interior: usize,
}

impl MissingPlane {
    pub fn total(self) -> usize {
        self.drill + self.edge + self.interior
    }
}

fn count_missing(at: &[(Point, bool)], mut near_drill: impl FnMut(Point) -> bool, mut on_edge: impl FnMut(Point) -> bool) -> MissingPlane {
    let mut out = MissingPlane::default();
    for (p, kicad) in at.iter().filter(|(_, kicad)| *kicad) {
        if near_drill(*p) {
            out.drill += 1;
        } else if on_edge(*p) {
            out.edge += 1;
        } else {
            out.interior += 1;
        }
    }
    out
}

/// Count only pixels KiCad has and ours lacks, as in [`Apart::missing`], by [`MissingPlane`].
pub fn missing_plane_by_cause(board: &Board, at: &[(Point, bool)]) -> MissingPlane {
    let holes = drills(board);
    Causes::of(board, &holes).missing(at)
}

/// Full scan of every hole and edge for each pixel, kept as the reference for [`missing_plane_by_cause`].
pub fn missing_plane_by_cause_full_scan(board: &Board, at: &[(Point, bool)]) -> MissingPlane {
    let holes = drills(board);
    count_missing(at, |p| near_drill(&holes, p), |p| on_edge(board, p))
}

/// Missing pixels by cause for a layer of `kind`, checking the causes total the full missing count
/// on planes and leaving every other layer without plane causes.
pub fn missing_plane_by_kind(board: &Board, kind: Option<CopperKind>, at: &[(Point, bool)], counts: DifferenceCounts) -> MissingPlane {
    let holes = drills(board);
    Causes::of(board, &holes).missing_for(kind, at, counts)
}

type Holes = Vec<(bool, i64, Vec<(i64, i64)>)>;

/// Every hole drilled by the files in `dir`: whether it is plated, its size, and its ends to a micron.
fn holes(dir: &Path) -> Holes {
    use coppercraft_gerber::read::{Geom, Kind};
    let near = |v: i64| (v as f64 / 1000.0).round() as i64;
    let mut out: Holes = vec![];
    for l in coppercraft_gerber::read::read_path(dir).unwrap().iter().filter(|l| l.kind == Kind::Drill) {
        let plated = !l.name.to_uppercase().contains("NPTH");
        out.extend(l.objs.iter().map(|o| {
            let (d, pts) = match &o.geom {
                Geom::Disc { at, d } => (*d, vec![*at]),
                Geom::Stroke { width, pts } => (*width, pts.clone()),
                Geom::Poly(_) => panic!("a drill file has an area"),
            };
            let mut ends: Vec<_> = pts.iter().map(|p| (near(p.x), near(p.y))).collect();
            ends.sort_unstable();
            ends.dedup();
            (plated, near(d), ends)
        }));
    }
    out.sort();
    // Two holes in one place are drilled once by some and twice by others.
    out.dedup();
    out
}

/// How many holes of `a` have none like them in `b`, two microns apart at most.
fn missing(a: &Holes, b: &Holes) -> (usize, String) {
    let close = |p: &(i64, i64), q: &(i64, i64)| (p.0 - q.0).abs() <= 2 && (p.1 - q.1).abs() <= 2;
    let same = |h: &&(bool, i64, Vec<(i64, i64)>)| b.iter().any(|o| o.0 == h.0 && (o.1 - h.1).abs() <= 1 && o.2.len() == h.2.len() && o.2.iter().zip(&h.2).all(|(p, q)| close(p, q)));
    let none: Vec<_> = a.iter().filter(|h| !same(h)).collect();
    (none.len(), none.iter().take(4).map(|h| format!("{h:?}")).collect::<Vec<_>>().join("; "))
}

/// What two plots of a layer do not have in common.
pub struct Apart {
    pub what: String,
    pub n: usize,
    /// Pixels KiCad has and ours does not: copper or ink missing from ours.
    pub missing: usize,
    /// Pixels ours has and KiCad does not: copper or ink extra in ours.
    pub extra: usize,
    /// For a copper plane layer, missing pixels near a via or pad drill hole.
    pub missing_drill: usize,
    /// For a copper plane layer, missing pixels on the board's outer perimeter or a cutout.
    pub missing_edge: usize,
    /// For a copper plane layer, missing pixels away from holes and boundaries.
    pub missing_interior: usize,
    /// For a copper layer, whether the design's stack makes it a plane or a signal layer.
    pub kind: Option<CopperKind>,
    pub some: String,
    /// Where, and whether KiCad has something there.
    #[allow(dead_code)]
    pub at: Vec<(Point, bool)>,
}

/// Whether a copper layer is a plane or a signal layer of the design's stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopperKind {
    Plane,
    Signal,
}

impl CopperKind {
    fn name(self) -> &'static str {
        match self {
            CopperKind::Plane => "plane",
            CopperKind::Signal => "signal",
        }
    }
}

/// The kind of each copper layer of `board`, top to bottom, as [`raster::copper_keys`] names them.
pub fn copper_kinds(board: &Board) -> Vec<CopperKind> {
    coppercraft_model::copper::layers(board)
        .iter()
        .map(|l| {
            let plane = board.stack.layers.iter().find(|s| s.layer == Some(*l)).is_some_and(|s| s.kind == StackKind::Plane);
            if plane { CopperKind::Plane } else { CopperKind::Signal }
        })
        .collect()
}

/// One copper layer's missing and extra pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopperLayerDiff {
    pub what: String,
    pub missing: usize,
    pub extra: usize,
    pub missing_drill: usize,
    pub missing_edge: usize,
    pub missing_interior: usize,
    pub kind: Option<CopperKind>,
}

/// Missing and extra copper pixels by layer and by plane or signal kind, with counts only.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CopperSummary {
    pub layers: Vec<CopperLayerDiff>,
    pub plane_missing: usize,
    pub plane_extra: usize,
    pub plane_missing_drill: usize,
    pub plane_missing_edge: usize,
    pub plane_missing_interior: usize,
    pub signal_missing: usize,
    pub signal_extra: usize,
    pub unknown_missing: usize,
    pub unknown_extra: usize,
}

impl CopperSummary {
    /// Count the copper layers of `apart` without any names or positions of the design.
    pub fn of(apart: &[Apart]) -> Self {
        let mut out = CopperSummary::default();
        for a in apart.iter().filter(|a| a.what.starts_with("Copper")) {
            match a.kind {
                Some(CopperKind::Plane) => {
                    out.plane_missing += a.missing;
                    out.plane_extra += a.extra;
                    out.plane_missing_drill += a.missing_drill;
                    out.plane_missing_edge += a.missing_edge;
                    out.plane_missing_interior += a.missing_interior;
                }
                Some(CopperKind::Signal) => {
                    out.signal_missing += a.missing;
                    out.signal_extra += a.extra;
                }
                None => {
                    out.unknown_missing += a.missing;
                    out.unknown_extra += a.extra;
                }
            }
            out.layers.push(CopperLayerDiff {
                what: a.what.clone(),
                missing: a.missing,
                extra: a.extra,
                missing_drill: a.missing_drill,
                missing_edge: a.missing_edge,
                missing_interior: a.missing_interior,
                kind: a.kind,
            });
        }
        out
    }
}

impl fmt::Display for CopperSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "copper differences by layer:")?;
        for l in &self.layers {
            write!(f, " {} {} missing {} extra {}", l.what, l.kind.map_or("unknown", CopperKind::name), l.missing, l.extra)?;
            if l.kind == Some(CopperKind::Plane) {
                write!(f, " drill missing {} edge missing {} interior missing {}", l.missing_drill, l.missing_edge, l.missing_interior)?;
            }
        }
        write!(
            f,
            "; plane missing {} extra {}; signal missing {} extra {}; unknown missing {} extra {}; plane drill missing {} edge missing {} interior missing {}",
            self.plane_missing,
            self.plane_extra,
            self.signal_missing,
            self.signal_extra,
            self.unknown_missing,
            self.unknown_extra,
            self.plane_missing_drill,
            self.plane_missing_edge,
            self.plane_missing_interior
        )
    }
}

/// A layer as KiCad and as we plot it.
struct Pair {
    area: Rect,
    kicad: Raster,
    ours: Raster,
}

pub const PIXEL: i64 = 40_000;

/// The names KiCad plots a board's `count` copper layers under, top to bottom.
pub fn kicad_copper_layers(count: usize) -> Vec<String> {
    (0..count).map(|i| if i == 0 { "F.Cu".to_string() } else if i + 1 == count { "B.Cu".to_string() } else { format!("In{i}.Cu") }).collect()
}

impl Pair {
    fn of(k: &coppercraft_gerber::read::Layer, o: &coppercraft_gerber::read::Layer) -> Pair {
        let area = match (k.objs.is_empty(), o.objs.is_empty()) {
            (true, true) => Rect::new(Point::ZERO, Point::ZERO),
            (true, _) => o.extent(),
            (_, true) => k.extent(),
            _ => {
                let (mut area, other) = (k.extent(), o.extent());
                area.add(other.min);
                area.add(other.max);
                area
            }
        };
        Pair { area, kicad: raster(k, area, PIXEL), ours: raster(o, area, PIXEL) }
    }

    fn on(&self, r: &Raster, p: Point) -> bool {
        let (x, y) = ((p.x - self.area.min.x) / PIXEL, (p.y - self.area.min.y) / PIXEL);
        x >= 0 && y >= 0 && (x as usize) < r.width && r.bits.get(y as usize * r.width + x as usize) == Some(&true)
    }

    /// Whether `p` is mask that only KiCad takes away, for being narrower than `least` between our
    /// openings: no disc that wide fits between them and covers `p`. A pixel is let go for rounding.
    fn sliver(&self, p: Point, least: i64) -> bool {
        let disc = |r: i64| (-r..=r).flat_map(move |y| (-r..=r).map(move |x| (x, y))).filter(move |(x, y)| x * x + y * y <= r * r);
        let r = least / 2 / PIXEL;
        let to = |p: Point, (x, y)| p + pt(x * PIXEL, y * PIXEL);
        self.on(&self.kicad, p) && !self.on(&self.ours, p) && disc(r).all(|c| disc(r + 1).any(|o| self.on(&self.ours, to(to(p, c), o))))
    }
}

/// Pixels of 0.04 mm that differ on each layer between KiCad's Gerbers of `board` and ours, and
/// the holes only one of the two drills. Ours are of the `design`, or else of what we read from `board`.
pub fn plotted_apart(cli: &Path, board: &Path, design: Option<&Board>, dir: &Path) -> Vec<Apart> {
    let (theirs, ours) = (dir.join("kicad"), dir.join("ours"));
    std::fs::create_dir_all(&theirs).unwrap();
    let imported = import_project(board).unwrap();
    let design = design.unwrap_or(&imported.project.boards[0]);
    let kinds = copper_kinds(design);
    let keys = copper_keys(kinds.len());
    let kind_of = |what: &str| keys.iter().position(|k| k == what).map(|i| kinds[i]);
    let mut plot_layers = kicad_copper_layers(Copper::of(design).count());
    plot_layers.extend(["F.Mask", "B.Mask", "F.Paste", "B.Paste", "F.SilkS", "B.SilkS", "Edge.Cuts"].iter().map(|l| l.to_string()));
    let layers_arg = plot_layers.join(",");
    // The folder's name needs its last slash for the drill files.
    let to = format!("{}/", theirs.display());
    let gerbers = ["pcb", "export", "gerbers", "--layers", &layers_arg, "--no-protel-ext", "--subtract-soldermask", "-o", &to, board.to_str().unwrap()];
    let o = run(cli, &gerbers);
    assert!(o.status.success(), "{}", out_text(&o));
    let o = run(cli, &["pcb", "export", "drill", "--excellon-separate-th", "-o", &to, board.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    coppercraft_gerber::export(design, &ours, &coppercraft_gerber::Options { absolute: true, ..Default::default() }).unwrap();
    let (drilled, drills) = (holes(&theirs), holes(&ours));
    let (mut theirs, ours) = (layers(&theirs), layers(&ours));
    // Only the middle of an outline's line counts, and ours are 0.1 mm wide: a line of 1 um would miss every pixel.
    for o in theirs.iter_mut().filter(|(_, l)| l.kind == coppercraft_gerber::read::Kind::Profile).flat_map(|(_, l)| &mut l.objs) {
        if let coppercraft_gerber::read::Geom::Stroke { width, .. } = &mut o.geom {
            *width = (*width).max(100_000);
        }
    }
    let mut wide = HashMap::new();
    wide_texts(&coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(board).unwrap()).unwrap(), &mut wide);
    let letters = texts(design, &wide);
    let board_drills = coppercraft_shapes::drills(design);
    let causes = Causes::of(design, &board_drills);
    let rings = coppercraft_pour::rings_on_planes(design);
    let vias: HashMap<_, _> = design.items.iter().filter_map(|it| match &it.kind {
        Kind::Via(v) => Some((v.at, (it.id, v.diameter))),
        _ => None,
    }).collect();
    let layers = Copper::of(design);
    let mut out = vec![];
    for (what, (n, some)) in [("holes we lack", missing(&drilled, &drills)), ("holes KiCad lacks", missing(&drills, &drilled))] {
        out.push(Apart { what: format!("{what} of {}", drilled.len()), n, missing: 0, extra: 0, missing_drill: 0, missing_edge: 0, missing_interior: 0, kind: None, some, at: vec![] });
    }
    let ours_of = |what: &str| ours.iter().find(|((w, _), _)| w == what).map(|(_, l)| l);
    // Only a board that says so has them, and then we warn of it.
    let sliver = imported.warnings.iter().any(|w| w.contains("solder mask narrower than")).then(|| {
        let rule = imported.project.boards[0].rules.iter().find(|r| r.kind() == RuleKind::MinimumSolderMaskSliver).unwrap();
        rule.length("MINSOLDERMASKWIDTH").unwrap()
    });
    let masks: Vec<_> = theirs.iter().filter(|((w, _), _)| sliver.is_some() && w.starts_with("Mask")).filter_map(|((w, _), k)| Some((w, Pair::of(k, ours_of(w)?)))).collect();
    let mut seen = BTreeSet::new();
    for ((what, file), k) in &theirs {
        seen.insert(what.clone());
        let Some(o) = ours_of(what) else {
            out.push(Apart { what: what.clone(), n: usize::MAX, missing: 0, extra: 0, missing_drill: 0, missing_edge: 0, missing_interior: 0, kind: kind_of(what), some: format!("we have no {file}"), at: vec![] });
            continue;
        };
        let pair = Pair::of(k, o);
        let min = pair.area.min;
        let mut at: Vec<_> = differing(&pair.kicad, &pair.ours).iter().map(|(x, y, kicad)| (pt(min.x + *x as i64 * PIXEL, min.y + *y as i64 * PIXEL), *kicad)).collect();
        at.retain(|(p, _)| !in_text(&letters, what, *p) || what.starts_with("Profile") && causes.on_edge(*p));
        // Slivers of mask that KiCad takes away, and the silk of ours that stands on them.
        if let Some(least) = sliver {
            let side = what.rsplit(' ').next().unwrap();
            at.retain(|(p, kicad)| !masks.iter().any(|(w, m)| w.ends_with(side) && *kicad == what.starts_with("Mask") && (what.starts_with("Mask") || what.starts_with("Legend")) && m.sliver(*p, least.0)));
        }
        let mut counts = DifferenceCounts::default();
        for (_, kicad) in &at {
            counts.add(*kicad);
        }
        let say = |(p, k): &(Point, bool)| format!("{:.2},{:.2} {}", p.x as f64 / 1e6, -p.y as f64 / 1e6, if *k { "KiCad" } else { "ours" });
        let some: Vec<String> = at.iter().step_by((at.len() / 6).max(1)).take(6).map(say).collect();
        let kind = kind_of(what);
        let missing = causes.missing_for(kind, &at, counts);
        if missing.drill > 0 {
            let layer = layers.0[keys.iter().position(|k| k == what).unwrap()];
            let mut buckets = [0usize; 6];
            let mut sites = std::collections::HashSet::new();
            for &(p, theirs) in &at {
                if !theirs { continue; }
                let Some((i, d)) = causes.drills.candidates_at(p).map(|i| {
                    let h = &board_drills[i];
                    let (a, b) = h.slot.unwrap_or((h.at, h.at));
                    (i, distance_to_segment(p, a, b))
                }).min_by(|a,b| a.1.total_cmp(&b.1)) else { continue };
                sites.insert(i);
                let h = &board_drills[i];
                let bucket = if let Some(&(id, dia)) = vias.get(&h.at) {
                    if d > dia as f64 / 2.0 + PIXEL as f64 { 0 }
                    else if design.stripped_layers(id, None).contains(&layer) { 1 }
                    else if rings.off.get(&(id, h.at)).is_some_and(|off| off.contains(&layer)) { 2 }
                    else if d <= h.dia as f64 / 2.0 { 3 } else { 4 }
                } else { 5 };
                buckets[bucket] += 1;
            }
            eprintln!("plane differences at {} sites [outside via, stripped, removed, retained drill, retained ring, pad] {:?}", sites.len(), buckets);
        }
        out.push(Apart {
            what: what.clone(),
            n: at.len(),
            missing: counts.missing,
            extra: counts.extra,
            missing_drill: missing.drill,
            missing_edge: missing.edge,
            missing_interior: missing.interior,
            kind,
            some: some.join("; "),
            at,
        });
    }
    for ((what, file), _) in &ours {
        if !seen.contains(what) {
            out.push(Apart { what: what.clone(), n: usize::MAX, missing: 0, extra: 0, missing_drill: 0, missing_edge: 0, missing_interior: 0, kind: kind_of(what), some: format!("KiCad has no {file}"), at: vec![] });
        }
    }
    out
}
