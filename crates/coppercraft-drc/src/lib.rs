//! Design rule checks for a board: clearance, shorts, widths, holes, annular rings, board edge
//! distance, unrouted connections, placement (fab.rs), silk, mask and drill rules (mfg.rs) and
//! pour state, unconnected pins and routing layers (routing.rs), differential pairs and matched
//! lengths (hispeed.rs). Units are integer nanometres, Y up.

mod area;
mod bodies;
mod connect;
mod connected;
mod drills;
mod fab;
mod geom;
mod hispeed;
mod holds;
mod holes;
mod keepout;
mod length;
mod live;
mod material;
mod mfg;
mod missing_layer;
mod no_net;
pub mod names;
mod cut_off;
mod rats;
mod scopes;
mod parallel;
mod placement;
mod routing;
mod smd;
mod stranded;
mod vias;
mod select;
pub mod world;

pub use area::Areas;
pub use bodies::{BodyKind, BodyShape, Closest, body_clearance, judged_by_box};
pub use coppercraft_model::pairs::{Pair, diff_pairs};
pub use hispeed::{GroupNet, LengthGroup, length_groups, pair_apart, within_pair};
pub use mfg::text_box;
pub use length::{Delay, net_delays, net_length};
pub use routing::acute_angles;
pub use cut_off::{CutOff, cut_off};
pub use live::LiveRats;
pub use holds::{joins, parted};
pub use rats::{Rat, open_nets, ratsnest, ratsnest_in_drag};
pub use select::query;
pub use world::Info;

use coppercraft_geom::{Coord, Point, Polygon, Rect, mm, pt, to_mm};
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, *};
use coppercraft_model::rules::values::RuleValues;
use coppercraft_model::rules::{self as coppercraft_rules, Clearances, ObjectInfo, ObjectKind, applicable, of_kind};
use coppercraft_shapes::{self as shapes, Copper, Nets, Place, Removed, covers, font, slot_length};
use connected::{Uf, pad_islands};
use geom::{Geo, distance, distance_within, hole_geo, pad_geo};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// Overlap or contact tolerance in nanometres.
const TOUCH: f64 = 1.0;

/// Measurement slack for clearance limits in nanometres (one micron, the resolution DRC reports
/// in). Imported coordinates are rounded to whole nanometres (Altium's unit is 2.54 nm) and arcs
/// and rounded corners are flattened, so a gap drawn exactly at the rule can measure a hair
/// short. Nothing a fab could see.
pub const SLACK: f64 = 1000.0;
/// How far a size may be past its limit from converting between mil and mm alone: 0.4 mm of via
/// is 399999 nm in an Altium file.
const ROUNDING: Coord = 10;

/// How far a flattened arc may stray from the true one, in nanometres.
pub const ARC_TOLERANCE: Coord = 400;

/// Fallback limits, used for any rule kind a board has no rule of at all (so a board with only
/// some rules, or none, is still checked for everything).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    pub clearance: Coord,
    pub min_width: Coord,
    pub min_hole: Coord,
    pub min_annular: Coord,
    pub edge_clearance: Coord,
}

impl Default for Rules {
    fn default() -> Self {
        Rules { clearance: mm(0.2), min_width: mm(0.15), min_hole: mm(0.3), min_annular: mm(0.13), edge_clearance: mm(0.3) }
    }
}

impl Rules {
    /// These limits as board-wide Altium rules, named "Default".
    pub fn rule_set(&self) -> Vec<Rule> {
        let len = |c: Coord| coppercraft_rules::format_length(c);
        let mk = |kind: RuleKind, values: &[(&str, String)]| {
            let mut r = Rule::new(kind, "Default", i64::MAX / 2);
            for (k, v) in values {
                r.set(k, v.clone());
            }
            r
        };
        vec![
            mk(RuleKind::Clearance, &[("GAP", len(self.clearance)), ("GENERICCLEARANCE", len(self.clearance))]),
            mk(RuleKind::ShortCircuit, &[("ALLOWED", "FALSE".into())]),
            mk(RuleKind::UnRoutedNet, &[]),
            mk(RuleKind::Width, &[("MINLIMIT", len(self.min_width))]),
            mk(RuleKind::HoleSize, &[("ABSOLUTEVALUES", "TRUE".into()), ("MINLIMIT", len(self.min_hole))]),
            mk(RuleKind::MinimumAnnularRing, &[("MINIMUMRING", len(self.min_annular))]),
            mk(RuleKind::BoardOutlineClearance, &[("GAP", len(self.edge_clearance))]),
        ]
    }
}

/// The kinds the checker reads.
const CHECKED: &[RuleKind] = &[
    RuleKind::Clearance,
    RuleKind::ShortCircuit,
    RuleKind::UnRoutedNet,
    RuleKind::Width,
    RuleKind::HoleSize,
    RuleKind::MinimumAnnularRing,
    RuleKind::BoardOutlineClearance,
];

/// Whether [`check`] reads rules of `kind`: those in [`CHECKED`], which fall back to
/// [`Rules::default`], and those checked only where a board has such a rule.
pub fn checks(kind: &RuleKind) -> bool {
    use RuleKind as K;
    CHECKED.contains(kind)
        || matches!(
            kind,
            K::RoutingVias | K::RoutingLayers | K::DiffPairsRouting | K::MatchedLengths | K::Length | K::ViasUnderSmd | K::MaximumViaCount | K::ParallelSegment | K::RoomDefinition | K::PermittedLayers | K::SmdToCorner | K::SmdNeckDown | K::ModifiedPolygon | K::PolygonConnect | K::UnConnectedPin | K::ComponentClearance | K::SilkToSolderMaskClearance | K::SilkToSilkClearance | K::MinimumSolderMaskSliver | K::HoleToHoleClearance | K::NetAntennae | K::Height
        )
}

/// The rules [`check`] uses: the board's own, plus a [`Rules::default`] rule for each checked
/// kind the board has no rule of.
pub fn effective_rules(board: &Board) -> Vec<Rule> {
    let mut out = board.rules.clone();
    for r in Rules::default().rule_set() {
        let k = r.kind();
        if CHECKED.contains(&k) && !board.rules.iter().any(|b| b.kind() == k) {
            out.push(r);
        }
    }
    if !board.rules.iter().any(|b| b.kind() == RuleKind::ComponentClearance) {
        // Altium's default: 10 mil horizontally, infinite vertically (no VERTICALGAP).
        let mut r = Rule::new(RuleKind::ComponentClearance, "Default", i64::MAX / 2);
        r.set("GAP", coppercraft_rules::format_length(254_000));
        out.push(r);
    }
    // A scoped override leaves the default thermal relief in force for other pads.
    let has_board_wide_polygon_connect = board.rules.iter()
        .any(|rule| rule.kind() == RuleKind::PolygonConnect && rule.queries().0.is_all());
    if !has_board_wide_polygon_connect && board.items.iter().any(|i| matches!(i.kind, pcb::Kind::Pour(_))) {
        let mut r = Rule::new(RuleKind::PolygonConnect, "Default", i64::MAX);
        r.set("CONNECTSTYLE", "Relief");
        r.set("RELIEFENTRIES", "4");
        r.set("RELIEFCONDUCTORWIDTH", coppercraft_rules::format_length(254_000));
        r.set("AIRGAPWIDTH", coppercraft_rules::format_length(254_000));
        out.push(r);
    }
    // Altium's defaults for the manufacturing rules a fab order cares about: a board with none
    // of a kind is still checked against them.
    for (kind, key, gap) in MFG_DEFAULTS {
        if !board.rules.iter().any(|b| b.kind() == *kind) {
            let mut r = Rule::new(kind.clone(), "Default", i64::MAX / 2);
            r.set(key, coppercraft_rules::format_length(*gap));
            out.push(r);
        }
    }
    out
}

/// Altium's default value for each manufacturing rule kind, as (kind, key, value): hole to hole
/// and mask sliver 10 mil, silk to mask and silk to silk 0. Altium has no default Net Antennae rule.
const MFG_DEFAULTS: &[(RuleKind, &str, Coord)] = &[
    (RuleKind::HoleToHoleClearance, "GAP", 254_000),
    (RuleKind::MinimumSolderMaskSliver, "MINSOLDERMASKWIDTH", 254_000),
    (RuleKind::SilkToSolderMaskClearance, "MINSILKSCREENTOMASKGAP", 0),
    (RuleKind::SilkToSilkClearance, "SILKTOSILKCLEARANCE", 0),
];

/// The rules a run checks: [`effective_rules`] that are enabled and that the checker reads, as
/// (rule kind, rule name). Empty only when the board turned every one of them off.
pub fn evaluated_rules(board: &Board) -> Vec<(RuleKind, String)> {
    effective_rules(board).iter().filter(|r| r.enabled() && !silent(r) && !vias::by_template(r) && checks(&r.kind())).map(|r| (r.kind(), r.name().to_string())).collect()
}

/// The rule guides routing, but DRC reports nothing under it.
fn silent(r: &Rule) -> bool {
    r.get("DRCCHECK") == Some("FALSE")
}

/// The violation kind a rule of `kind` reports, when it has one.
pub fn violation_kind(kind: &RuleKind) -> Option<Kind> {
    use RuleKind as K;
    Some(match kind {
        K::Clearance => Kind::Clearance,
        K::ShortCircuit => Kind::Short,
        K::Width => Kind::Width,
        K::HoleSize => Kind::Hole,
        K::MinimumAnnularRing => Kind::AnnularRing,
        K::RoutingVias => Kind::ViaSize,
        K::BoardOutlineClearance => Kind::EdgeClearance,
        K::UnRoutedNet => Kind::Unrouted,
        K::ComponentClearance => Kind::ComponentClearance,
        K::SilkToSolderMaskClearance => Kind::SilkToSolderMask,
        K::SilkToSilkClearance => Kind::SilkToSilk,
        K::MinimumSolderMaskSliver => Kind::MaskSliver,
        K::HoleToHoleClearance => Kind::HoleToHole,
        K::NetAntennae => Kind::NetAntenna,
        K::Height => Kind::Height,
        K::ModifiedPolygon => Kind::UnpouredPolygon,
        K::PolygonConnect => Kind::PolygonConnect,
        K::UnConnectedPin => Kind::UnconnectedPin,
        K::RoutingLayers => Kind::RoutingLayer,
        K::DiffPairsRouting => Kind::DiffPair,
        K::MatchedLengths => Kind::MatchedLength,
        K::Length => Kind::NetLength,
        K::ParallelSegment => Kind::ParallelSegment,
        K::RoomDefinition => Kind::Room,
        K::PermittedLayers => Kind::PermittedLayer,
        K::SmdToCorner => Kind::SmdToCorner,
        K::SmdNeckDown => Kind::SmdNeckDown,
        K::ViasUnderSmd => Kind::ViaUnderSmd,
        K::MaximumViaCount => Kind::ViaCount,
        _ => return None,
    })
}

/// `0.3mm`: millimetres, at most three decimals.
fn mm_str(c: Coord) -> String {
    let s = format!("{:.3}", to_mm(c));
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{s}mm")
}

/// `Clearance (Power) 0.3mm`.
fn label(r: &Rule, value: &str) -> String {
    if value.is_empty() { format!("{} ({})", r.kind(), r.name()) } else { format!("{} ({}) {value}", r.kind(), r.name()) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Clearance,
    Short,
    Width,
    Hole,
    AnnularRing,
    /// A via's diameter or hole outside its RoutingVias rule.
    ViaSize,
    EdgeClearance,
    Unrouted,
    /// Copper on a layer the board's stack does not have: no fab file has it. One for each layer and
    /// kind of object.
    MissingLayer,
    /// Copper drawn on the board that is on no net. A warning, one for each connected piece.
    NoNet,
    /// Copper inside a keepout region.
    KeepOut,
    /// Overlapping component courtyards.
    ComponentClearance,
    /// Silkscreen on a solder mask opening.
    SilkToSolderMask,
    /// Silkscreen of two objects running into each other.
    SilkToSilk,
    /// A solder mask web between two openings too thin to make.
    MaskSliver,
    /// Two drilled holes too close together.
    HoleToHole,
    /// A track end that connects to nothing (NetAntennae).
    NetAntenna,
    /// A component taller (or shorter) than its Height rule allows.
    Height,
    /// A pour whose fill is out of date or missing (UnpouredPolygon).
    UnpouredPolygon,
    /// A pad or via joined to its pour by fewer thermal spokes than the PolygonConnect rule asks.
    PolygonConnect,
    /// A pad on a net that nothing connects to (UnConnectedPin).
    UnconnectedPin,
    /// A track or arc on a layer its RoutingLayers rule does not allow.
    RoutingLayer,
    /// A differential pair's track off its width, its two nets too close, or running apart for
    /// longer than its DiffPairsRouting rule allows.
    DiffPair,
    /// A net shorter than the longest under its MatchedLengths rule by more than the tolerance.
    MatchedLength,
    /// A net's routed length outside its Length rule's minimum or maximum.
    NetLength,
    /// A part outside the room its RoomDefinition rule keeps it in, or inside one it keeps it out of.
    Room,
    /// Tracks on different nets running side by side closer than a ParallelSegment rule allows.
    ParallelSegment,
    /// A part on a side its PermittedLayers rule bans.
    PermittedLayer,
    /// A track turning too soon after leaving an SMD pad (SMDToCorner).
    SmdToCorner,
    /// A track wider than its SMD neck-down percentage of the pad it meets (SMDNeckDown).
    SmdNeckDown,
    /// A via inside an SMD pad where the ViasUnderSMD rule forbids it.
    ViaUnderSmd,
    /// A net with more vias than its MaximumViaCount rule allows.
    ViaCount,
    /// Two tracks meeting at less than 90 degrees (an acid trap). Advice from [`acute_angles`] for
    /// design.check; DRC does not report it.
    AcuteAngle,
    /// A component's courtyard outside or overhanging the board outline. A warning: Altium has
    /// no such rule, and edge connectors often overhang on purpose.
    ComponentOffBoard,
    /// A rule whose scope names a component class the board does not have, so it checks no part. A warning.
    /// Also a rule whose scope uses a function or property that cannot be evaluated, and one in delay
    /// units on a stack that does not say how fast signals travel.
    UncheckedScope,
    /// Parts under a rule that tests 3D bodies that hold nothing to test. A warning, one for the board.
    UncheckedPart,
    /// Pads or vias of the board's Altium file that the model cannot hold, so files for a fab can be
    /// wrong ([`Board::not_held`]). One for each sentence of the import.
    ImportLoss,
}

impl Kind {
    /// "error", or "warning" for findings that do not stop a board being made.
    pub fn severity(self) -> &'static str {
        if matches!(self, Kind::ComponentOffBoard | Kind::AcuteAngle | Kind::UncheckedScope | Kind::UncheckedPart | Kind::NoNet) { "warning" } else { "error" }
    }
}

/// What a violation points at.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemRef {
    /// A free board item.
    Item(Id),
    /// A pad of a component.
    Pad { designator: String, pad: String },
    /// Another primitive inside a component's footprint.
    Part { designator: String, id: Id },
}

impl std::fmt::Display for ItemRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ItemRef::Item(id) => write!(f, "item {}", id.0),
            ItemRef::Pad { designator, pad } => write!(f, "{designator}.{pad}"),
            ItemRef::Part { designator, id } => write!(f, "{designator} item {}", id.0),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Violation {
    pub kind: Kind,
    pub message: String,
    pub at: Point,
    pub items: Vec<ItemRef>,
}

struct Obj {
    layer: usize,
    /// Index into `Ctx::infos` (one per source primitive, shared by its copies).
    info: usize,
    net: Option<NetId>,
    geo: Geo,
    /// Distinct per source primitive; the copies of one through pad on every layer share it.
    owner: usize,
    key: ItemRef,
    is_pad: bool,
}

/// Objects in buckets per layer, to find the ones near a box without trying every object.
struct Near(HashMap<usize, coppercraft_geom::RectGrid>);

impl Near {
    /// Indices of the objects on `layer` whose boxes touch `r`, in object order.
    fn at(&self, layer: usize, r: Rect) -> Vec<usize> {
        let mut out = vec![];
        if let Some(grid) = self.0.get(&layer) {
            grid.any_candidate(r, |i, _| {
                out.push(i);
                false
            });
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

struct Ctx<'a> {
    board: &'a Board,
    rules: &'a [Rule],
    /// The smallest and largest width each Width rule allows, by the rule's place in `rules` and
    /// the copper position.
    widths: HashMap<(usize, usize), (Option<Coord>, Option<Coord>)>,
    /// What the rules' per-layer values call each copper position.
    rule_layers: Vec<Option<String>>,
    infos: Vec<Info>,
    nets: Nets,
    copper: Copper,
    objs: Vec<Obj>,
    out: Vec<Violation>,
    owners: usize,
    /// Centre and angle of each pad, by owner: where its thermal spokes point.
    pad_frames: HashMap<usize, (Point, f64)>,
    /// Owners of pads whose hole is not plated: their layers are not joined.
    unplated: HashSet<usize>,
    /// Owners that are pads no bigger than their hole on any layer: they have no copper around it.
    ringless: HashSet<usize>,
    /// Owners that are copper of a net tie part, with that part: inside one net tie, copper of
    /// different nets may touch.
    ties: HashMap<usize, Id>,
    removed: Removed<'a>,
    stranded: Vec<stranded::Stranded>,
}

/// Run every check on a board, driven by its rules (see [`effective_rules`]). A rule with
/// `DRCCHECK=FALSE` still guides routing but is checked as if disabled (an Altium design whose
/// batch DRC leaves that rule kind out imports this way). Only a differential pair rule stays on:
/// it still takes its tracks from the Width rule.
pub fn check(board: &Board) -> Vec<Violation> {
    let mut rules = effective_rules(board);
    for r in rules.iter_mut().filter(|r| silent(r) && r.kind() != RuleKind::DiffPairsRouting) {
        r.set_enabled(false);
    }
    let mut out = check_rules(board, &rules);
    let at = coppercraft_model::panel::outline_box(board);
    let at = if at.is_empty() { Point::ZERO } else { at.centre() };
    out.extend(board.not_held.iter().map(|w| Violation { kind: Kind::ImportLoss, message: w.clone(), at, items: vec![] }));
    out
}

/// What [`check`] finds about the free board items `ids`, looking only at copper, keepouts and
/// the board edge near them. For teardrops, whose other checks cannot name them.
pub fn check_near(board: &Board, ids: &HashSet<Id>) -> Vec<Violation> {
    if ids.is_empty() {
        return vec![];
    }
    let mut rules = effective_rules(board);
    for r in rules.iter_mut().filter(|r| silent(r) && r.kind() != RuleKind::DiffPairsRouting) {
        r.set_enabled(false);
    }
    let mut cx = Ctx::flatten(board, &rules);
    cx.pairs_near(ids);
    cx.edges_some(board, Some(ids));
    cx.keepouts_some(board, Some(ids));
    cx.out.retain(|v| v.items.iter().any(|r| matches!(r, ItemRef::Item(id) if ids.contains(id))));
    cx.out
}

/// Run every check with exactly `rules` (no fallbacks).
pub fn check_rules(board: &Board, rules: &[Rule]) -> Vec<Violation> {
    let step = |n, what| _ = coppercraft_model::progress::report(what, n, 8);
    step(0, "Checking sizes");
    let mut cx = Ctx::flatten(board, rules);
    cx.unsupported_scopes();
    cx.unknown_layers();
    cx.missing_layers(board);
    step(1, "Checking clearances");
    cx.pairs(board);
    step(2, "Checking the board edge");
    cx.edges(board);
    step(3, "Checking what the fab can make");
    cx.fab(board);
    cx.mfg(board);
    cx.report_stranded();
    step(4, "Checking for open connections");
    cx.routing(board);
    cx.vias();
    step(5, "Checking part placement");
    cx.placement(board);
    step(6, "Checking parallel tracks and pad entries");
    cx.parallel();
    cx.smd_entry();
    step(7, "Checking high-speed nets");
    cx.hispeed(board);
    names::rewrite(board, &mut cx.out);
    cx.out
}

/// A shape as DRC measures it, arcs as chords within `tol`.
fn geos(shape: shapes::Shape, tol: Coord) -> Vec<Geo> {
    match shape {
        shapes::Shape::Line(a, b, width) => vec![Geo::capsule(a, b, width)],
        shapes::Shape::Arc(arc, width) => arc.flatten(tol).windows(2).map(|w| Geo::capsule(w[0], w[1], width)).collect(),
        shapes::Shape::Area(g) => vec![Geo::polygon(shapes::rings(g))],
    }
}

impl<'a> Ctx<'a> {
    /// The objects `keep` picks, bucketed for [`Near::at`].
    fn near(&self, keep: impl Fn(&Obj) -> bool) -> Near {
        let mut grids: HashMap<usize, coppercraft_geom::RectGrid> = HashMap::new();
        for (i, o) in self.objs.iter().enumerate().filter(|(_, o)| keep(o)) {
            grids.entry(o.layer).or_insert_with(|| coppercraft_geom::RectGrid::new(1_000_000)).insert(i, o.geo.bbox);
        }
        Near(grids)
    }

    /// A board with nothing on it yet.
    fn new(board: &'a Board, rules: &'a [Rule]) -> Ctx<'a> {
        Ctx { board, rules, widths: HashMap::new(), rule_layers: coppercraft_model::copper::rule_layers(board), infos: vec![], nets: Nets::of(board), copper: Copper::of(board), objs: vec![], out: vec![], owners: 0, pad_frames: HashMap::new(), unplated: HashSet::new(), ringless: HashSet::new(), ties: HashMap::new(), removed: Removed::of(board), stranded: vec![] }
    }

    /// Every copper primitive of the board, checking sizes against `rules` on the way.
    fn flatten(board: &'a Board, rules: &'a [Rule]) -> Ctx<'a> {
        let mut cx = Ctx::new(board, rules);
        for item in &board.items {
            cx.item(item, Place::FREE, None);
        }
        for comp in &board.components {
            for item in &comp.footprint.items {
                cx.item(item, Place::of(comp), Some(comp));
            }
        }
        cx
    }

    fn add(&mut self, layer: usize, net: Option<NetId>, geo: Geo, owner: usize, key: &ItemRef, is_pad: bool) {
        self.objs.push(Obj { layer, info: owner, net, geo, owner, key: key.clone(), is_pad });
    }

    /// Altium's name for a layer as seen from the world (after a bottom-side flip).
    fn layer_name(&self, l: Layer, mirror: bool) -> Option<String> {
        self.copper.name(l, mirror)
    }

    fn info(&self, item: &Item, comp: Option<&Component>) -> Info {
        Info::item(self.board, &self.nets, &self.copper, item, comp)
    }

    fn item(&mut self, item: &Item, xf: Place, comp: Option<&Component>) {
        let owner = self.owners;
        self.owners += 1;
        let info = self.info(item, comp);
        self.infos.push(info);
        if let Some(c) = comp.filter(|c| c.is_net_tie()) {
            self.ties.insert(owner, c.id);
        }
        let designator = comp.map(|c| c.designator.as_str());
        let key = match (&item.kind, designator) {
            (pcb::Kind::Pad(p), Some(d)) => ItemRef::Pad { designator: d.to_string(), pad: p.name.clone() },
            (_, Some(d)) => ItemRef::Part { designator: d.to_string(), id: item.id },
            (_, None) => ItemRef::Item(item.id),
        };
        match &item.kind {
            pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Fill { .. } | pcb::Kind::Region { kind: RegionKind::Copper | RegionKind::Teardrop, .. } => {
                let ends = match &item.kind {
                    pcb::Kind::Track { layer, a, width, .. } => Some((*layer, *width, xf.p(*a))),
                    pcb::Kind::Arc { layer, arc, width } => Some((*layer, *width, xf.arc(arc).start_point())),
                    _ => None,
                };
                if let Some((layer, width, at)) = ends.filter(|(layer, ..)| layer.is_copper()) {
                    self.width(owner, (layer, xf.mirror()), width, &key, at);
                }
                self.shape(&item.kind, xf, item.net, owner, &key);
            }
            pcb::Kind::Via(v) => self.via(item, v, xf, owner, &key),
            pcb::Kind::Pad(p) => self.pad(item, p, comp.map(|c| c.id), xf, owner, &key),
            pcb::Kind::Pour(p) => {
                for g in &p.fill {
                    let geo = Geo::polygon(shapes::rings(xf.polygon(g)));
                    self.put(p.layer, xf, p.net.or(item.net), &[geo], owner, &key);
                }
            }
            pcb::Kind::Text(t) if t.layer.is_copper() => self.text(t, xf, item.net, owner, &key),
            // One owner for all it draws, so its own lines and text never clash.
            pcb::Kind::Dimension(d) if d.layer.is_copper() => {
                for kind in d.shapes() {
                    match kind {
                        pcb::Kind::Text(text) => self.text(&text, xf, item.net, owner, &key),
                        kind => self.shape(&kind, xf, item.net, owner, &key),
                    }
                }
            }
            _ => {}
        }
    }

    /// `geos` on every copper layer that `layer` lands on.
    fn put(&mut self, layer: Layer, xf: Place, net: Option<NetId>, geos: &[Geo], owner: usize, key: &ItemRef) {
        for p in self.copper.targets(layer, xf.mirror()) {
            for geo in geos {
                self.add(p, net, geo.clone(), owner, key, false);
            }
        }
    }

    /// A track, arc, fill or region. Chords are finer than [`SLACK`], so an arc's sagitta cannot
    /// fail a gap drawn at the rule.
    fn shape(&mut self, kind: &pcb::Kind, xf: Place, net: Option<NetId>, owner: usize, key: &ItemRef) {
        if let Some((layer, shape)) = shapes::Shape::of(kind, xf).filter(|(layer, _)| !self.copper.targets(*layer, false).is_empty()) {
            self.put(layer, xf, net, &geos(shape, ARC_TOLERANCE), owner, key);
        }
    }

    /// Copper text as the Gerber plots it: its strokes, or its filled TrueType outlines.
    fn text(&mut self, t: &Text, xf: Place, net: Option<NetId>, owner: usize, key: &ItemRef) {
        let placed = xf.text(t);
        let geos: Vec<Geo> = if placed.font.is_stroke() {
            font::board_text(&placed).into_iter().map(|(a, b)| Geo::capsule(a, b, t.stroke)).collect()
        } else {
            font::board_outline(&placed).into_iter().map(|g| Geo::polygon(shapes::rings(g))).collect()
        };
        self.put(t.layer, xf, net, &geos, owner, key);
    }

    fn width(&mut self, owner: usize, (layer, mirror): (Layer, bool), width: Coord, key: &ItemRef, at: Point) {
        let Some(r) = applicable(self.rules, &RuleKind::Width, &self.infos[owner], None) else { return };
        let Some(&position) = self.copper.targets(layer, mirror).first() else { return };
        let Some(rule) = self.rules.iter().position(|x| std::ptr::eq(x, r)) else { return };
        let (min, max) = *self.widths.entry((rule, position)).or_insert_with(|| {
            if let Some(width) = world::profile_width(r, &self.board.stack, &self.board.impedance, self.copper.0[position]) {
                return (Some(width - SLACK as Coord), Some(width + SLACK as Coord));
            }
            let RuleValues::Width(w) = r.values() else { return (None, None) };
            let w = routing::width_there(&w, self.rule_layers[position].as_ref());
            (w.min.map(|l| l.0), w.max.map(|l| l.0))
        });
        let range = match (min, max) {
            (Some(a), Some(b)) => format!("{}..{}", mm_str(a), mm_str(b)),
            (Some(a), None) => format!("min {}", mm_str(a)),
            (None, Some(b)) => format!("max {}", mm_str(b)),
            (None, None) => return,
        };
        let msg = if min.is_some_and(|m| width < m - ROUNDING) {
            "under the minimum"
        } else if max.is_some_and(|m| width > m + ROUNDING) {
            "over the maximum"
        } else {
            return;
        };
        self.out.push(Violation { kind: Kind::Width, message: format!("{}: {key}: width {:.3} mm is {msg}", label(r, &range), to_mm(width)), at, items: vec![key.clone()] });
    }

    /// Checks a drill of `dia`. `ring` is the narrowest copper around it, and the layer that is on
    /// when it is narrower than elsewhere.
    fn hole(&mut self, owner: usize, dia: Coord, ring: Option<(Coord, Option<Layer>)>, key: &ItemRef, at: Point) {
        let info = &self.infos[owner];
        if let Some(r) = applicable(self.rules, &RuleKind::HoleSize, info, None)
            && let RuleValues::HoleSize(h) = r.values()
            && h.absolute != Some(false)
        {
            let (min, max) = (h.min.map(|l| l.0), h.max.map(|l| l.0));
            let bad = if min.is_some_and(|m| dia < m - ROUNDING) {
                Some(("under the minimum", min.unwrap_or_default()))
            } else if max.is_some_and(|m| dia > m + ROUNDING) {
                Some(("over the maximum", max.unwrap_or_default()))
            } else {
                None
            };
            if let Some((msg, limit)) = bad {
                let m = format!("{}: {key}: hole {:.3} mm is {msg} {}", label(r, ""), to_mm(dia), mm_str(limit));
                self.out.push(Violation { kind: Kind::Hole, message: m, at, items: vec![key.clone()] });
            }
        }
        if let Some((copper, layer)) = ring
            && let Some(r) = applicable(self.rules, &RuleKind::MinimumAnnularRing, &self.infos[owner], None)
            && let Some(min) = r.length("MINIMUMRING")
        {
            let ring = (copper - dia) / 2;
            if ring < min.0 - ROUNDING {
                let on = layer.and_then(|l| self.copper.name(l, false)).map_or(String::new(), |n| format!(" on {n}"));
                let m = format!("{}: {key}: annular ring {:.3} mm{on} is under the minimum", label(r, &mm_str(min.0)), to_mm(ring));
                self.out.push(Violation { kind: Kind::AnnularRing, message: m, at, items: vec![key.clone()] });
            }
        }
    }

    fn via(&mut self, item: &Item, v: &Via, xf: Place, owner: usize, key: &ItemRef) {
        let at = xf.p(v.at);
        self.hole(owner, v.hole, Some((v.diameter, None)), key, at);
        self.via_size(owner, v, key, at);
        let Some((a, b)) = self.copper.via(v, xf) else { return };
        let bare = self.removed.item(item.id);
        for p in a..=b {
            // Without a pad on a layer, only the barrel is there; an internal plane never has pads.
            let size = if bare.contains(&self.copper.0[p]) || matches!(self.copper.0[p], Layer::Plane(_)) { v.hole } else { v.diameter };
            self.add(p, item.net, Geo::capsule(at, at, size), owner, key, false);
        }
    }

    /// RoutingVias: the via's diameter and hole within the rule's min..max, unless it goes by template.
    fn via_size(&mut self, owner: usize, v: &Via, key: &ItemRef, at: Point) {
        let Some(r) = applicable(self.rules, &RuleKind::RoutingVias, &self.infos[owner], None).filter(|r| !vias::by_template(r)) else { return };
        let RuleValues::RoutingVias(rv) = r.values() else { return };
        let checks = [("diameter", v.diameter, rv.min_width.map(|l| l.0), rv.max_width.map(|l| l.0)), ("hole", v.hole, rv.min_hole.map(|l| l.0), rv.max_hole.map(|l| l.0))];
        for (what, size, min, max) in checks {
            let (msg, limit) = if let Some(m) = min.filter(|m| size < *m - ROUNDING) {
                ("under the minimum", m)
            } else if let Some(m) = max.filter(|m| size > *m + ROUNDING) {
                ("over the maximum", m)
            } else {
                continue;
            };
            let m = format!("{}: {key}: via {what} {:.3} mm is {msg} {}", label(r, ""), to_mm(size), mm_str(limit));
            self.out.push(Violation { kind: Kind::ViaSize, message: m, at, items: vec![key.clone()] });
        }
    }

    fn pad(&mut self, item: &Item, pad: &Pad, comp: Option<Id>, xf: Place, owner: usize, key: &ItemRef) {
        let at = xf.p(pad.at);
        let angle = xf.angle(pad.angle);
        self.pad_frames.insert(owner, (at, angle));
        let net = pad.net.or(item.net);
        if pad.hole.as_ref().is_some_and(|h| !h.plated) {
            self.unplated.insert(owner);
        }
        if pad.hole.as_ref().is_some_and(|h| self.copper.pad(pad, xf).filter(|on| on.here).all(|on| covers(h, on.size))) {
            self.ringless.insert(owner);
        }
        let removed = self.removed.pad(item.id, comp, &pad.name);
        // The narrowest the pad gets on the layers it has copper on.
        let across = pad.size.x.min(pad.size.y);
        let mut narrow: Option<(Coord, Layer)> = None;
        // A drill goes through every layer, whether or not the pad has copper there.
        for on in self.copper.pad(pad, xf).filter(|on| on.here || pad.hole.is_some()) {
            // Without a pad, as on a plane, a hole is only its barrel, connecting to the plane or not.
            let bare = !self.copper.has_pad(pad, &on, removed);
            let width = on.size.x.min(on.size.y);
            if !bare && width > 0 && narrow.is_none_or(|n| width < n.0) {
                narrow = Some((width, self.copper.0[on.at]));
            }
            if !bare && let Some(g) = pad_geo(at, angle, on.shape, on.size) {
                self.add(on.at, net, g, owner, key, true);
            }
            // Where the pad does not cover the drill, the hole itself is in the way: a plated
            // one is copper of the pad's net, any other keeps all copper out.
            if let Some(h) = &pad.hole
                && (bare || on.size.x < slot_length(h) || on.size.y < h.diameter)
            {
                self.add(on.at, net.filter(|_| h.plated), hole_geo(at, angle, h), owner, key, true);
            }
        }
        if let Some(h) = &pad.hole {
            let ring = (h.plated && h.slot.is_none()).then(|| narrow.map_or((across, None), |(w, l)| (w, (w != across).then_some(l))));
            self.hole(owner, h.diameter, ring, key, at);
        }
    }

    /// The nets that each piece of net tie copper on no net joins: those of the tie's pads that it
    /// touches, itself or through other copper of the tie. A pad is no such piece.
    fn tie_nets(&self) -> HashMap<usize, HashSet<NetId>> {
        let mut parts: HashMap<(Id, usize), Vec<usize>> = HashMap::new();
        for (i, o) in self.objs.iter().enumerate() {
            if let Some(&tie) = self.ties.get(&o.owner) {
                parts.entry((tie, o.layer)).or_default().push(i);
            }
        }
        if parts.is_empty() {
            return HashMap::new();
        }
        let (mut uf, mut at_pads) = (self.copper_islands(), vec![]);
        for part in parts.values() {
            for (n, &i) in part.iter().enumerate() {
                for &j in &part[n + 1..] {
                    let (a, b) = (&self.objs[i], &self.objs[j]);
                    if a.is_pad && b.is_pad || distance_within(&a.geo, &b.geo, TOUCH + 1.0).is_none_or(|(d, _)| d > TOUCH) {
                        continue;
                    }
                    match (a.is_pad, b.is_pad) {
                        (true, _) => at_pads.push((j, a.net)),
                        (_, true) => at_pads.push((i, b.net)),
                        _ => uf.union(i, j),
                    }
                }
            }
        }
        let mut nets: HashMap<usize, HashSet<NetId>> = HashMap::new();
        for (i, net) in at_pads {
            nets.entry(uf.find(i)).or_default().extend(net);
        }
        let bare = parts.into_values().flatten().filter(|&i| !self.objs[i].is_pad && self.objs[i].net.is_none());
        bare.filter_map(|i| Some((i, nets.get(&uf.find(i))?.clone()))).collect()
    }

    /// The clearance or short between objects `i` and `j`, in the order the sweep looks at them,
    /// with its distance and the violation it makes.
    fn pair_fault(&self, clearances: &Clearances<'_>, tie_nets: &HashMap<usize, HashSet<NetId>>, opened: &HashSet<(usize, usize)>, margin: Coord, i: usize, j: usize) -> Option<(f64, Violation)> {
        let tie_joins = |copper: usize, net: Option<NetId>| net.is_some_and(|n| tie_nets.get(&copper).is_some_and(|nets| nets.contains(&n)));
        let (oi, oj) = (&self.objs[i], &self.objs[j]);
        // Copper of one net, on no net, or of one item never clashes.
        if oi.net == oj.net || oi.owner == oj.owner {
            return None;
        }
        // A net tie joins its nets on purpose.
        if self.ties.get(&oi.owner).is_some_and(|t| self.ties.get(&oj.owner) == Some(t)) || tie_joins(i, oj.net) || tie_joins(j, oi.net) {
            return None;
        }
        // Nothing at `margin` or beyond can short or break a clearance.
        let (d, at) = distance_within(&oi.geo, &oj.geo, margin as f64 + 1.0)?;
        let both = oi.net.is_some() && oj.net.is_some();
        let (ia, ib) = (&self.infos[oi.info], &self.infos[oj.info]);
        let (kind, message) = if both && d <= TOUCH {
            let r = applicable(self.rules, &RuleKind::ShortCircuit, ia, Some(ib))?;
            if matches!(r.values(), RuleValues::ShortCircuit(sc) if sc.allowed == Some(true)) {
                return None;
            }
            (Kind::Short, format!("{}: {{a}} and {{b}} on different nets touch", label(r, "")))
        } else {
            // No clearance rule asks for more than `margin`. Copper may come up to a bare hole
            // of its own net, and an area run over it, where the drill does not open the net.
            if d + SLACK >= margin as f64 || ia.net.is_some() && ia.net == ib.net && !opened.contains(&(i.min(j), i.max(j))) {
                return None;
            }
            let (r, gap) = clearances.between(ia, ib)?;
            if d + SLACK >= gap as f64 {
                return None;
            }
            (Kind::Clearance, format!("{}: {{a}} and {{b}} are {:.3} mm apart", label(r, &mm_str(gap)), to_mm(d.max(0.0).round() as Coord)))
        };
        let (ka, kb) = if oi.key <= oj.key { (oi.key.clone(), oj.key.clone()) } else { (oj.key.clone(), oi.key.clone()) };
        let message = message.replace("{a}", &ka.to_string()).replace("{b}", &kb.to_string());
        Some((d, Violation { kind, message, at, items: vec![ka, kb] }))
    }

    /// Clearance and shorts, from one sweep over each layer, then what is not connected.
    fn pairs(&mut self, board: &Board) {
        let clearances = Clearances::of(self.rules);
        // At least TOUCH, so copper of two nets that near is a short on a board without a clearance too.
        let margin = clearances.reach().max(TOUCH as Coord);
        let tie_nets = self.tie_nets();
        // One violation per pair of items, at their closest pieces (a pour is many pieces).
        let mut seen: HashMap<(Kind, ItemRef, ItemRef), (usize, f64)> = HashMap::new();
        let mut found = vec![];
        for layer in 0..self.copper.count() {
            let mut idx: Vec<usize> = (0..self.objs.len()).filter(|&i| self.objs[i].layer == layer).collect();
            idx.sort_by_key(|&i| self.objs[i].geo.bbox.min.x);
            let opened = self.opened(&idx);
            for (a, &i) in idx.iter().enumerate() {
                let bi = self.objs[i].geo.bbox;
                for &j in &idx[a + 1..] {
                    let bj = self.objs[j].geo.bbox;
                    if bj.min.x > bi.max.x + margin {
                        break;
                    }
                    if bj.min.y > bi.max.y + margin || bj.max.y < bi.min.y - margin {
                        continue;
                    }
                    let Some((d, v)) = self.pair_fault(&clearances, &tie_nets, &opened, margin, i, j) else { continue };
                    let key = (v.kind, v.items[0].clone(), v.items[1].clone());
                    match seen.get_mut(&key) {
                        Some((k, best)) if d < *best => {
                            found[*k] = v;
                            *best = d;
                        }
                        Some(_) => {}
                        None => {
                            seen.insert(key, (found.len(), d));
                            found.push(v);
                        }
                    }
                }
            }
        }
        self.out.extend(found);
        let mut joined = self.connected();
        self.unrouted(board, &mut joined);
        self.find_stranded(board, &mut joined);
        self.no_net(board);
    }

    /// [`Ctx::pairs`]'s clearances and shorts, only for the free items `ids` and what lies near
    /// them. The same violations as the full sweep, for those items.
    fn pairs_near(&mut self, ids: &HashSet<Id>) {
        let clearances = Clearances::of(self.rules);
        let margin = clearances.reach().max(TOUCH as Coord);
        let tie_nets = self.tie_nets();
        let near = self.near(|_| true);
        let list: Vec<usize> = self.objs.iter().enumerate().filter(|(_, o)| matches!(&o.key, ItemRef::Item(id) if ids.contains(id))).map(|(i, _)| i).collect();
        let changed: HashSet<usize> = list.iter().copied().collect();
        if changed.is_empty() {
            return;
        }
        let mut seen: HashMap<(Kind, ItemRef, ItemRef), (usize, f64)> = HashMap::new();
        let mut found = vec![];
        let mut opened: HashMap<usize, HashSet<(usize, usize)>> = HashMap::new();
        for (done, &i) in list.iter().enumerate() {
            if done.is_multiple_of(32) {
                let _ = coppercraft_model::progress::report("Checking clearances", done, list.len());
            }
            let o = &self.objs[i];
            for j in near.at(o.layer, o.geo.bbox.inflate(margin)) {
                if j == i || changed.contains(&j) && j < i {
                    continue;
                }
                let (a, b) = if (self.objs[i].geo.bbox.min.x, i) < (self.objs[j].geo.bbox.min.x, j) { (i, j) } else { (j, i) };
                let same_net = self.infos[self.objs[a].info].net.is_some() && self.infos[self.objs[a].info].net == self.infos[self.objs[b].info].net;
                let none: HashSet<(usize, usize)> = HashSet::new();
                let opened: &HashSet<(usize, usize)> = if same_net {
                    let layer = self.objs[a].layer;
                    let set: &HashSet<(usize, usize)> = opened.entry(layer).or_insert_with(|| {
                        let mut idx: Vec<usize> = (0..self.objs.len()).filter(|&k| self.objs[k].layer == layer).collect();
                        idx.sort_by_key(|&k| self.objs[k].geo.bbox.min.x);
                        self.opened(&idx)
                    });
                    set
                } else {
                    &none
                };
                let Some((d, v)) = self.pair_fault(&clearances, &tie_nets, opened, margin, a, b) else { continue };
                let key = (v.kind, v.items[0].clone(), v.items[1].clone());
                match seen.get_mut(&key) {
                    Some((k, best)) if d < *best => {
                        found[*k] = v;
                        *best = d;
                    }
                    Some(_) => {}
                    None => {
                        seen.insert(key, (found.len(), d));
                        found.push(v);
                    }
                }
            }
        }
        self.out.extend(found);
    }

    fn unrouted(&mut self, board: &Board, uf: &mut Uf) {
        let mut islands: HashMap<NetId, Vec<(usize, usize)>> = HashMap::new();
        let pads = self.pad_islands(uf);
        // The islands each non-plated pad has a side on.
        let mut split: HashMap<usize, (usize, Vec<usize>)> = HashMap::new();
        for &(root, i) in &pads {
            let o = &self.objs[i];
            if self.unplated.contains(&o.owner) {
                split.entry(o.owner).or_insert((i, vec![])).1.push(root);
            }
        }
        for (root, i) in pads {
            let Some(net) = self.objs[i].net else { continue };
            let list = islands.entry(net).or_default();
            if !list.iter().any(|(r, _)| *r == root) {
                list.push((root, i));
            }
        }
        let mut nets: Vec<_> = islands.into_iter().collect();
        nets.sort_by_key(|(n, _)| *n);
        for (net, list) in nets {
            let name = board.net_name(net).unwrap_or("?");
            let (_, head) = list[0];
            let Some(rule) = applicable(self.rules, &RuleKind::UnRoutedNet, &self.infos[self.objs[head].info], None) else { continue };
            let tag = label(rule, "");
            for &(root, i) in &list[1..] {
                let o = &self.objs[i];
                let at = o.geo.bbox.centre();
                let to = &self.objs[head].key;
                // A pad with a side on each island is where the net is broken.
                let through = split.values().filter(|(_, roots)| roots.contains(&list[0].0) && roots.contains(&root)).map(|&(i, _)| i).min();
                let message = if let Some(p) = through {
                    format!("{tag}: net {name}: the two sides of {} are not connected (its hole is not plated): join them with a via, or plate the pad", self.objs[p].key)
                } else {
                    format!("{tag}: net {name}: {} is not connected to {to}", o.key)
                };
                self.out.push(Violation { kind: Kind::Unrouted, message, at, items: vec![self.objs[head].key.clone(), o.key.clone()] });
            }
        }
    }

    /// Copper too close to the board edge or a cutout, or off the board altogether.
    fn edges(&mut self, board: &Board) {
        self.edges_some(board, None);
    }

    /// [`Ctx::edges`] for only the free items `ids` when given.
    pub(crate) fn edges_some(&mut self, board: &Board, only: Option<&HashSet<Id>>) {
        let material = material::Material::of(board);
        let segs = material.edges();
        if segs.is_empty() {
            return;
        }
        let edge: Vec<Geo> = segs.iter().map(|(a, b)| Geo::capsule(*a, *b, 0)).collect();
        let off = material.off();
        let mut seen: HashSet<ItemRef> = HashSet::new();
        let mut found = vec![];
        let total = match only {
            Some(ids) => self.objs.iter().filter(|o| matches!(&o.key, ItemRef::Item(id) if ids.contains(id))).count(),
            None => 0,
        };
        let mut done = 0usize;
        for o in &self.objs {
            if only.is_some_and(|ids| !matches!(&o.key, ItemRef::Item(id) if ids.contains(id))) || seen.contains(&o.key) {
                continue;
            }
            if total > 0 && done.is_multiple_of(32) {
                let _ = coppercraft_model::progress::report("Checking the board edge", done, total);
            }
            done += 1;
            let Some(rule) = applicable(self.rules, &RuleKind::BoardOutlineClearance, &self.infos[o.info], None) else { continue };
            let Some(limit) = rule.length("GAP").map(|l| l.0) else { continue };
            let probe: Rect = o.geo.bbox.inflate(limit);
            let mut best: Option<(f64, Point)> = None;
            for (e, (a, b)) in edge.iter().zip(&segs) {
                if !probe.intersects(&Rect::new(*a, *b)) {
                    continue;
                }
                let (d, at) = distance(&o.geo, e);
                if d + SLACK < limit as f64 && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, at));
                }
            }
            if let Some((d, at)) = best {
                seen.insert(o.key.clone());
                let message = format!("{}: {} is {:.3} mm from the board edge", label(rule, &mm_str(limit)), o.key, to_mm(d.max(0.0).round() as Coord));
                found.push(Violation { kind: Kind::EdgeClearance, message, at, items: vec![o.key.clone()] });
            } else if let Some(&(at, _)) = o.geo.segs.first().filter(|(p, _)| off(*p)) {
                // Clear of every edge, so wholly on one side of them: one point tells which.
                seen.insert(o.key.clone());
                let message = format!("{}: {} is off the board (outside the outline or inside a cutout); move it onto the board or delete it", label(rule, &mm_str(limit)), o.key);
                found.push(Violation { kind: Kind::EdgeClearance, message, at, items: vec![o.key.clone()] });
            }
        }
        self.out.extend(found);
    }
}

impl PartialOrd for ItemRef {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ItemRef {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.to_string().cmp(&other.to_string())
    }
}

#[cfg(test)]
mod tests;
