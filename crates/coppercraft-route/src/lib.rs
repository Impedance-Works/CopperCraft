//! Interactive routing: the engine behind the router tool, usable headless.
//!
//! An [`InteractiveRoute`] starts on a pad, track, via or point, and on every mouse move
//! ([`InteractiveRoute::move_to`]) proposes the new copper from the last fixed point to the cursor:
//! walking around obstacles at the clearance DRC asks for, stopping at the first one, ignoring them,
//! or shoving other nets' tracks and vias aside. [`InteractiveRoute::fix`] keeps what is proposed
//! (a click), [`InteractiveRoute::switch_layer`] drops a via and carries on on the next layer, and
//! [`InteractiveRoute::commit`] glosses the result and returns the [`Changes`] to apply.
//! Units are integer nanometres, Y up.

mod gate;
mod holes;
mod index;
mod join;
mod live_pair;
mod pair;
mod pair_ends;
mod pair_find;
mod pair_gap;
mod pair_lead;
mod pair_map;
mod pair_path;
mod pair_shape;
mod pair_steer;
mod pair_style;
mod pair_vias;
mod pairck;
mod push;
mod room;
mod search;
mod shove;
mod stretched;
mod skew_sites;
mod stitch;
mod tune;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod gate_tests;
#[cfg(test)]
mod pair_gap_tests;
#[cfg(test)]
mod pair_grid_tests;
#[cfg(test)]
mod pair_in_line_tests;
#[cfg(test)]
mod pair_clean_tests;
#[cfg(test)]
mod pair_straight_tests;
#[cfg(test)]
mod pair_tests;
#[cfg(test)]
mod pair_via_tests;
#[cfg(test)]
mod pair_work_tests;

pub use stretched::Stretched;
pub use coppercraft_drc::ItemRef;
pub use gate::{Checked, check_pair, check_route};
pub use join::{Tie, Ties, join_duplicates};
pub use live_pair::{InteractivePair, PairNumbers, PairProposal, PairStart, SteerOptions, pair_start_near};
pub use pair_find::Hop;
pub use pairck::pair_geometry;
pub use search::dedup;
pub use push::{Dragged, ends, new_clash, push_aside, push_aside_with};
pub use room::{ARC_TOLERANCE, Room, extent};
pub use pair::{Pair, PairEnd, PairOptions, PairRoute, PairRules, Skew, pair_end, pair_rules, pair_width_limits, pairs, route_pair, skew};
pub use skew_sites::{SkewSite, skew_sites};
pub use stitch::{Anchor, Teardrop, TeardropOptions, Teardrops, ViaSpec, preferred_via, preferred_via_for, shield, stitch, stitching_vias, teardrops, teardrops_gone, teardrops_in_scope, teardrops_of};
pub use tune::pattern;
pub use tune::group_limits::{GroupLimits, InterBlock, PairLimits, group_limits};
pub use tune::intra::{IntraSuggestion, suggest_intra, suggest_intra_for};
pub use tune::{Along, Corners, NoRoom, PatternOptions, RouteDirection, Run, RunSelector, RunTuned, Style, TuneOptions, Tuned, select_run, select_run_directed, tune_fitted, tune_fitted_with, tune_length, tune_length_with, tune_pair, tune_pair_with, tune_run};

use coppercraft_drc::Info;
use coppercraft_drc::world::{Shape, distance};
use coppercraft_geom::{Arc, Coord, Point, mm, pt};
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use coppercraft_model::rules::ObjectKind;
use index::{Field, Index, Key, Ob, Wall};
use search::Piece;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

// Router work done on this thread, for tests that must not depend on machine speed.
#[cfg(test)]
thread_local! {
    pub(crate) static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Counts one unit of router work; absent outside tests.
#[cfg(test)]
#[inline]
pub(crate) fn count() {
    WORK.with(|c| c.set(c.get() + 1));
}

/// What the head does about obstacles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Straight through; collisions are only reported.
    Ignore,
    /// Stop just short of the first obstacle (highlight and stop).
    Stop,
    /// Hug around obstacles at the rule clearance.
    #[default]
    Walkaround,
    /// Push other nets' tracks and vias aside; pads, footprint copper and the board edge stay put.
    Shove,
    /// Hug around obstacles, and push them aside only where there is no way around.
    HugPush,
}

/// How corners are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Corner {
    #[default]
    #[serde(rename = "45")]
    D45,
    #[serde(rename = "90")]
    D90,
    /// 45 degree lines with arcs in the corners.
    #[serde(rename = "arc45")]
    Arc45,
    /// 90 degree lines with arcs in the corners.
    #[serde(rename = "arc90")]
    Arc90,
    #[serde(rename = "any")]
    Any,
}

impl Corner {
    /// Corners rounded with arcs.
    pub fn arcs(self) -> bool {
        matches!(self, Corner::Arc45 | Corner::Arc90)
    }
}

/// The room a pair's two halves keep on a layer while one of them is dragged: the rule's gap,
/// capped at the gap they had before the drag when that was less.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairGap {
    pub layer: Layer,
    pub nets: [NetId; 2],
    pub gap: Coord,
}

/// Where a route starts.
#[derive(Debug, Clone, PartialEq)]
pub enum Start {
    /// A point; the net is taken from the copper under it.
    Point(Point),
    /// A component pad, `"R1.2"`.
    Pad(String),
    /// A free track (its first end) or via.
    Item(Id),
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub mode: Mode,
    pub corner: Corner,
    /// Overrides the net found at the start.
    pub net: Option<NetId>,
    /// Track width; default: the Width rule's preferred width.
    pub width: Option<Coord>,
    /// Via (diameter, hole); default: the RoutingVias rule's preferred sizes.
    pub via: Option<(Coord, Coord)>,
    /// Corner arc radius in `arc45` and `arc90` modes; default four track widths.
    pub arc_radius: Option<Coord>,
    /// Keep every fixed point (click or waypoint) as a corner when glossing on commit; by default
    /// commit may cut corners across them.
    pub keep_points: bool,
    /// Take the bend that carries on from the piece before (see [`InteractiveRoute::heading`]),
    /// and let Space hold for one piece only, as routing by hand does. Off, every leg is planned
    /// alike and a flip holds until the next, so a recorded route gives the same copper.
    pub straight_on: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Seg {
    pub layer: Layer,
    pub a: Point,
    pub b: Point,
    pub width: Coord,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArcSeg {
    pub layer: Layer,
    pub arc: Arc,
    pub width: Coord,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewVia {
    pub at: Point,
    pub diameter: Coord,
    pub hole: Coord,
    pub from: Layer,
    pub to: Layer,
}

/// Existing copper the route pushed aside.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Moved {
    /// These tracks (one connected line, in order) become this path, with the same layer, width
    /// and net. Its ends stay where they were unless they sat on a moved via.
    Line { ids: Vec<Id>, layer: Layer, width: Coord, path: Vec<Point> },
    Via { id: Id, at: Point },
}

impl Moved {
    /// The existing items this replaces.
    pub fn ids(&self) -> Vec<Id> {
        match self {
            Moved::Line { ids, .. } => ids.clone(),
            Moved::Via { id, .. } => vec![*id],
        }
    }
}

/// Pushes so far, with the board item indices each one replaces.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pushed {
    pub list: Vec<(Vec<usize>, Moved)>,
    pub items: HashSet<usize>,
}

impl Pushed {
    pub fn add(&mut self, items: Vec<usize>, m: Moved) {
        self.items.extend(items.iter().copied());
        self.list.push((items, m));
    }
    pub fn extend(&mut self, o: Pushed) {
        for (i, m) in o.list {
            self.add(i, m);
        }
    }
}

/// What the route would add and move: the fixed part plus the head to the cursor.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Proposal {
    pub net: Option<NetId>,
    pub tracks: Vec<Seg>,
    pub arcs: Vec<ArcSeg>,
    pub vias: Vec<NewVia>,
    pub moved: Vec<Moved>,
    /// What the head runs into (to highlight).
    pub blocked: Vec<ItemRef>,
    /// The head reached the cursor.
    pub reached: bool,
    /// Where the head ends.
    pub end: Point,
    /// The layer the head is on.
    pub layer: Layer,
}

/// A committed route, ready for [`Changes::apply`].
pub type Changes = Proposal;

impl Proposal {
    /// How many new item ids [`Proposal::apply`] needs.
    pub fn ids_needed(&self) -> usize {
        let extra: usize = self.moved.iter().map(|m| if let Moved::Line { ids, path, .. } = m { path.len().saturating_sub(1).saturating_sub(ids.len()) } else { 0 }).sum();
        self.tracks.len() + self.arcs.len() + self.vias.len() + extra
    }

    /// Add the new copper to a board and move what was pushed; returns the new item ids.
    pub fn apply(&self, board: &mut Board, ids: &mut impl Iterator<Item = Id>) -> Vec<Id> {
        let mut out = vec![];
        let mut next = || {
            let id = ids.next().unwrap_or_default();
            out.push(id);
            id
        };
        let net = self.net;
        let mut add = vec![];
        let mut gone: HashSet<Id> = HashSet::new();
        for m in &self.moved {
            match m {
                Moved::Via { id, at } => {
                    if let Some(pcb::Item { kind: pcb::Kind::Via(v), .. }) = board.items.iter_mut().find(|it| it.id == *id).map(|it| &mut **it) {
                        v.at = *at;
                    }
                }
                Moved::Line { ids, layer, width, path } => {
                    let inet = board.items.iter().find(|it| Some(&it.id) == ids.first()).and_then(|it| it.net);
                    for (k, w) in path.windows(2).enumerate() {
                        let reuse = ids.get(k).and_then(|id| board.items.iter_mut().find(|it| it.id == *id));
                        match reuse {
                            Some(it) => it.kind = pcb::Kind::Track { layer: *layer, a: w[0], b: w[1], width: *width },
                            None => add.push(pcb::Item { id: next(), origin: None, net: inet, kind: pcb::Kind::Track { layer: *layer, a: w[0], b: w[1], width: *width } }),
                        }
                    }
                    gone.extend(ids.iter().skip(path.len().saturating_sub(1)).copied());
                }
            }
        }
        board.items.retain(|it| !gone.contains(&it.id));
        for t in &self.tracks {
            add.push(pcb::Item { id: next(), origin: None, net, kind: pcb::Kind::Track { layer: t.layer, a: t.a, b: t.b, width: t.width } });
        }
        for a in &self.arcs {
            add.push(pcb::Item { id: next(), origin: None, net, kind: pcb::Kind::Arc { layer: a.layer, arc: a.arc, width: a.width } });
        }
        for v in &self.vias {
            add.push(pcb::Item { id: next(), origin: None, net, kind: pcb::Kind::Via(pcb::Via { at: v.at, diameter: v.diameter, hole: v.hole, from: v.from, to: v.to, mask: Default::default() }) });
        }
        board.items.extend(add.into_iter().map(Into::into));
        out
    }
}

#[derive(Debug, Clone, Default)]
struct Head {
    pieces: Vec<Piece>,
    moved: Pushed,
    blocked: Vec<ItemRef>,
    reached: bool,
    end: Point,
}

/// One interactive route in progress.
pub struct InteractiveRoute {
    board: Board,
    ix: Index,
    opts: Options,
    net: Option<NetId>,
    width: Coord,
    via: (Coord, Coord),
    layer: usize,
    /// What the rules see of our track on each layer.
    infos: Vec<Info>,
    via_info: Info,
    anchor: Point,
    /// Fixed copper: layer, width when it was fixed, and the piece.
    fixed: Vec<(usize, Coord, Piece)>,
    vias: Vec<NewVia>,
    /// Holes of the pair this route is part of, which are not on the board yet.
    pair_holes: Vec<coppercraft_drc::world::Drill>,
    /// Pushes kept by `fix`.
    moved: Pushed,
    /// How many of them an earlier route of this router has handed out already.
    sent: usize,
    /// Copper laid since the index was made, to keep clear of.
    laid: Vec<Wall>,
    head: Head,
    flip: bool,
    /// The way the track the route starts on runs into the start, when it starts on a free end.
    lead: Option<Point>,
    /// Where each fix ended (kept by gloss with `keep_points`).
    points: HashSet<Point>,
    /// Free tracks by (layer, end point), and free vias by position, for finding lines.
    ends: HashMap<(Layer, Point), Vec<usize>>,
    vias_at: HashMap<Point, Vec<usize>>,
    /// Which way pushed copper goes (a drag's direction), when it is known.
    push_dir: Option<Point>,
    /// Pair rooms a push keeps, for the nets whose partner is being dragged.
    pair_gaps: Vec<PairGap>,
    /// The pairs of the nets pushed so far.
    mates: pair_gap::Mates,
}

/// What a route of one net starts with.
struct Sizes {
    /// What the rules see of our track on each layer.
    infos: Vec<Info>,
    via: (Coord, Coord),
    via_info: Info,
    width: Coord,
}

impl Sizes {
    fn of(ix: &Index, board: &Board, opts: &Options, net: Option<NetId>, layer: usize) -> Sizes {
        let infos: Vec<Info> = (0..ix.world.layers.len()).map(|l| ix.world.info(board, ObjectKind::Track, net, Some(l), None)).collect();
        let probe = ix.world.info(board, ObjectKind::Via, net, None, None);
        let via = opts.via.or_else(|| ix.world.preferred_via(&probe)).unwrap_or((mm(0.6), mm(0.3)));
        let via_info = ix.world.info(board, ObjectKind::Via, net, None, Some(via.1));
        let width = opts.width.or_else(|| ix.world.width_on(&infos[layer], layer)).unwrap_or(mm(0.25));
        Sizes { infos, via, via_info, width }
    }
}

/// The net of the copper at a point, a pad's before any other.
fn net_at(ix: &Index, p: Point, layer: usize) -> Option<NetId> {
    let probe = Shape::capsule(p, p, 0);
    let mut hit: Option<&Ob> = None;
    for i in ix.near(layer, coppercraft_geom::Rect::new(p, p)) {
        let o = &ix.obs[i];
        if o.info.is_some() && coppercraft_drc::world::distance(&probe, &o.shape).0 <= 0.0 && hit.is_none_or(|h| !h.key.as_ref().is_some_and(is_pad) && o.key.as_ref().is_some_and(is_pad)) {
            hit = Some(o);
        }
    }
    hit.and_then(|o| o.net)
}

/// Refuse an internal plane, which cannot be routed on.
pub fn signal(board: &Board, l: Layer) -> Result<(), String> {
    coppercraft_model::copper::plane(board, l).map_or(Ok(()), |name| Err(format!("{name} is an internal plane, which cannot be routed on: pick a signal layer, or make {name} one in the layer stack")))
}

impl InteractiveRoute {
    /// Start routing from a pad, item or point. `layer` defaults to the pad's or the top layer.
    pub fn start(board: &Board, from: Start, layer: Option<Layer>, opts: Options) -> Result<InteractiveRoute, String> {
        let ix = Index::new(board);
        let is_item = matches!(from, Start::Item(_));
        let is_point = matches!(from, Start::Point(_));
        let from_pad = matches!(from, Start::Pad(_));
        let (at, own_layer, net) = match from {
            Start::Pad(r) => {
                let (des, num) = r.rsplit_once('.').ok_or_else(|| format!("`{r}` is not a pad reference like \"R1.2\""))?;
                let c = board.components.iter().find(|c| c.designator == des).ok_or_else(|| format!("no component {des} on the board (update the PCB first)"))?;
                let (item, pad) = c.footprint.items.iter().find_map(|i| match &i.kind {
                    pcb::Kind::Pad(p) if p.name == num => Some((i, p)),
                    _ => None,
                }).ok_or_else(|| format!("{des} has no pad {num}"))?;
                let l = Some(c.board_layer(pad.layer, ix.world.layers.len())).filter(|l| *l != Layer::MultiLayer);
                (c.placement.apply(pad.at), l, pad.net.or(item.net))
            }
            Start::Item(id) => {
                let it = board.items.iter().find(|i| i.id == id).ok_or_else(|| format!("no item {} on the board", id.0))?;
                match &it.kind {
                    pcb::Kind::Track { layer, a, .. } => (*a, Some(*layer), it.net),
                    pcb::Kind::Via(v) => (v.at, None, it.net),
                    pcb::Kind::Pad(p) => (p.at, (p.layer != Layer::MultiLayer).then_some(p.layer), p.net.or(it.net)),
                    _ => return Err(format!("item {} is not a track, via or pad (start on copper)", id.0)),
                }
            }
            Start::Point(p) => {
                let l = layer.and_then(|l| ix.world.layer_pos(l)).unwrap_or(0);
                (p, Some(ix.world.layers[l]), net_at(&ix, p, l))
            }
        };
        let want = layer.or(own_layer).unwrap_or(ix.world.layers[0]);
        let layer = ix.world.layer_pos(want).ok_or_else(|| format!("{want:?} is not a copper layer of this board"))?;
        // A track that is on a plane already can still be moved.
        if !is_item {
            signal(board, want)?;
        }
        if let (Some(l), Some(own)) = (own_layer.and_then(|l| ix.world.layer_pos(l)), &own_layer)
            && l != layer
            && !is_point
        {
            return Err(format!("the start is on {own:?}, not {want:?} (start on a through pad or via to change layer)"));
        }
        let net = opts.net.or(net);
        let Sizes { infos, via, via_info, width } = Sizes::of(&ix, board, &opts, net, layer);
        let head = Head { end: at, reached: true, ..Default::default() };
        let mut ends: HashMap<(Layer, Point), Vec<usize>> = HashMap::new();
        let mut vias_at: HashMap<Point, Vec<usize>> = HashMap::new();
        for (i, it) in board.items.iter().enumerate() {
            match &it.kind {
                pcb::Kind::Track { layer, a, b, .. } => {
                    ends.entry((*layer, *a)).or_default().push(i);
                    if a != b {
                        ends.entry((*layer, *b)).or_default().push(i);
                    }
                }
                pcb::Kind::Via(v) => vias_at.entry(v.at).or_default().push(i),
                _ => {}
            }
        }
        // On a pad, part's or free, or on a via, there is no one way to carry on.
        let on_pad = || {
            let free = |id: &Id| board.items.iter().any(|i| i.id == *id && matches!(i.kind, pcb::Kind::Pad(_)));
            ix.near(layer, coppercraft_geom::Rect::new(at, at)).map(|i| &ix.obs[i]).any(|o| {
                let pad = o.key.as_ref().is_some_and(|k| if let ItemRef::Item(id) = k { free(id) } else { is_pad(k) });
                pad && coppercraft_drc::world::distance(&Shape::capsule(at, at, 0), &o.shape).0 <= 0.0
            })
        };
        let lead = free_end(board, ix.world.layers[layer], at).filter(|_| !from_pad && !vias_at.contains_key(&at) && !on_pad());
        Ok(InteractiveRoute { board: board.clone(), ix, opts, net, width, via, layer, infos, via_info, anchor: at, fixed: vec![], vias: vec![], pair_holes: vec![], moved: Pushed::default(), sent: 0, laid: vec![], head, flip: false, lead, points: HashSet::new(), ends, vias_at, push_dir: None, pair_gaps: vec![], mates: Default::default() })
    }

    pub fn net(&self) -> Option<NetId> {
        self.net
    }
    /// Via (diameter, hole) a layer change drops.
    pub fn via(&self) -> (Coord, Coord) {
        self.via
    }

    pub fn width(&self) -> Coord {
        self.width
    }
    pub fn layer(&self) -> Layer {
        self.ix.world.layers[self.layer]
    }
    pub fn mode(&self) -> Mode {
        self.opts.mode
    }
    pub fn corner(&self) -> Corner {
        self.opts.corner
    }
    /// The last fixed point (where the head starts).
    pub fn anchor(&self) -> Point {
        self.anchor
    }
    pub fn set_mode(&mut self, m: Mode) {
        self.opts.mode = m;
    }
    pub fn set_width(&mut self, w: Coord) {
        self.width = w.max(1);
        self.opts.width = Some(self.width);
    }
    /// The via (diameter, hole) later layer changes drop.
    pub fn set_via(&mut self, via: (Coord, Coord)) {
        self.via = via;
        self.opts.via = Some(via);
        self.via_info = self.ix.world.info(&self.board, ObjectKind::Via, self.net, None, Some(via.1));
    }
    /// The net's Width rule on the current layer: smallest, preferred and largest width.
    pub fn width_limits(&self) -> [Option<Coord>; 3] {
        let (w, info) = (&self.ix.world, &self.infos[self.layer]);
        let (min, max) = w.width_range(info);
        [min, w.width_on(info, self.layer), max]
    }
    /// The net's RoutingVias rule: smallest, preferred and largest (diameter, hole).
    pub fn via_limits(&self) -> [(Option<Coord>, Option<Coord>); 3] {
        let probe = self.ix.world.info(&self.board, ObjectKind::Via, self.net, None, None);
        let [min, max] = self.ix.world.via_range(&probe);
        [min, self.ix.world.preferred_via(&probe).unzip(), max]
    }
    /// The way the track runs into [`InteractiveRoute::anchor`]: the last fixed piece, through a
    /// via or layer change too, else the track whose free end the route started on. The next
    /// piece carries straight on from it where it can.
    pub fn heading(&self) -> Option<Point> {
        let Some((_, _, last)) = self.fixed.iter().rev().find(|f| !matches!(f.2, Piece::Line(a, b) if a == b)) else { return self.lead };
        Some(match last {
            Piece::Line(a, b) => *b - *a,
            Piece::Arc(arc) => {
                let r = self.anchor - arc.centre;
                let along = pt(-r.y, r.x);
                if along.dot(self.anchor - arc.mid_point()) >= 0 { along } else { pt(r.y, -r.x) }
            }
        })
    }

    /// Whether the head to `p` takes the second of its two one-bend paths: the one that turns
    /// less from the [`InteractiveRoute::heading`], or the other one after Space.
    pub fn bend_swapped(&self, p: Point) -> bool {
        let way = self.heading().filter(|_| self.opts.straight_on);
        way.is_some_and(|h| search::second_is_straighter(h, self.anchor, p, self.opts.corner)) != self.flip
    }

    /// Swap which end of a one-bend head gets the bend (Space while routing), in every mode. It
    /// holds until the next [`InteractiveRoute::fix`] with [`Options::straight_on`], else until
    /// the next flip.
    pub fn flip_corner(&mut self) {
        self.flip = !self.flip;
    }
    /// The corner is flipped (see [`InteractiveRoute::flip_corner`]).
    pub fn flipped(&self) -> bool {
        self.flip
    }

    /// Propose the route from the anchor to `p`. Call on every mouse move.
    pub fn move_to(&mut self, p: Point) -> Proposal {
        self.head = self.plan(p);
        self.proposal()
    }

    /// Like [`InteractiveRoute::move_to`], for the app's live preview only: a way longer than
    /// three times the 45 degree distance plus ten millimetres counts as no way. The head then
    /// stops short of the first thing in its way, and the second value names the nearest thing
    /// on the straight line ("U3.4 (GND)").
    pub fn preview_to(&mut self, p: Point) -> (Proposal, Option<String>) {
        let head = self.plan(p);
        let way: f64 = head.pieces.iter().map(|x| match x {
            Piece::Line(a, b) => a.distance(*b),
            Piece::Arc(arc) => arc.radius as f64 * arc.sweep.abs().to_radians(),
        }).sum();
        let straight = search::cost(self.anchor, p, Corner::D45) as f64;
        let too_long = head.reached && way > 3.0 * straight + mm(10.0) as f64;
        if !head.reached || too_long {
            let walls = self.walls_of(&self.moved);
            let skip = |o: &Ob| o.src.is_some_and(|s| self.moved.items.contains(&s));
            let f = Field::new(&self.ix, self.layer, self.width, &self.infos[self.layer], self.net, &skip, &walls);
            let direct = search::stop(&f, self.anchor, p, Corner::Any, false);
            let blocked = self.nearest_on_line(&direct.blockers, &walls, p);
            if too_long {
                // In the corner style in use, so that the command draws the same track to this end.
                let mut stopped = search::stop(&f, self.anchor, p, self.opts.corner, self.bend_swapped(p));
                stopped.reached = false;
                self.head = self.head_from(&f, &stopped, Pushed::default());
            } else {
                self.head = head;
            }
            return (self.proposal(), blocked);
        }
        self.head = head;
        (self.proposal(), None)
    }

    /// Name the nearest of the obstacles `keys` along the straight line from the anchor to `p`.
    fn nearest_on_line(&self, keys: &[Key], walls: &[Wall], p: Point) -> Option<String> {
        let (a, d) = (self.anchor, p - self.anchor);
        let len2 = (d.x as f64) * (d.x as f64) + (d.y as f64) * (d.y as f64);
        let line = Shape::capsule(a, p, self.width);
        let mut best: Option<(f64, Key)> = None;
        for &k in keys {
            let shape = match k {
                Key::Ob(i) => &self.ix.obs[i].shape,
                Key::Wall(i) => &walls[i].shape,
            };
            let at = distance(&line, shape).1;
            let t = if len2 > 0.0 { ((at.x - a.x) as f64 * d.x as f64 + (at.y - a.y) as f64 * d.y as f64) / len2 } else { 0.0 };
            if best.is_none_or(|(b, _)| t < b) {
                best = Some((t, k));
            }
        }
        best.map(|(_, k)| self.describe(k, walls))
    }

    /// Keep the proposed head (a click) and continue from its end.
    pub fn fix(&mut self) {
        let head = std::mem::take(&mut self.head);
        self.fixed.extend(head.pieces.iter().map(|p| (self.layer, self.width, *p)));
        self.moved.extend(head.moved);
        self.anchor = head.end;
        self.points.insert(head.end);
        self.head = Head { end: head.end, reached: true, ..Default::default() };
        // Space was for that piece: the next one carries straight on again.
        self.flip &= !self.opts.straight_on;
    }

    /// The next copper layer down that takes tracks, from the bottom back to the top.
    pub fn next_layer(&self) -> Layer {
        let w = &self.ix.world.layers;
        w.iter().cycle().skip(self.layer + 1).take(w.len()).copied().find(|l| signal(&self.board, *l).is_ok()).unwrap_or(w[self.layer])
    }

    /// Fix the head, drop a through via at its end and continue on [`InteractiveRoute::next_layer`].
    pub fn switch_layer(&mut self) -> Result<NewVia, String> {
        self.switch_to(self.next_layer())
    }

    /// As [`InteractiveRoute::switch_layer`], to a given copper layer.
    pub fn switch_to(&mut self, to: Layer) -> Result<NewVia, String> {
        signal(&self.board, to)?;
        self.end_in_via(to)
    }

    /// Fix the head and drop a through via at its end that leads to `to`, which may be an internal
    /// plane. A plated hole of the net already there leads to it as it is: no second via is added.
    pub fn end_in_via(&mut self, to: Layer) -> Result<NewVia, String> {
        let next = self.ix.world.layer_pos(to).ok_or_else(|| format!("{} is not a copper layer of this board", to.word()))?;
        if next == self.layer {
            return Err("the route is already on that layer".into());
        }
        let at = self.head.end;
        let mut moved = self.moved.clone();
        moved.extend(self.head.moved.clone());
        let there = self.joined_at(at, next, &moved);
        let walls = self.walls_of(&moved);
        let skip = |o: &Ob| o.src.is_some_and(|s| moved.items.contains(&s));
        for l in 0..if there { 0 } else { self.ix.world.layers.len() } {
            let f = Field::new(&self.ix, l, self.via.0, &self.via_info, self.net, &skip, &walls);
            if let Some(k) = f.hits(at, at).first() {
                return Err(format!("no room for a via here: too close to {}", self.describe(*k, &walls)));
            }
        }
        let hole = self.ix.world.via_hole(at, self.via.1, &self.via_info, self.net);
        if !there && let Some(c) = self.hole_clash(&hole, &moved) {
            return Err(format!("no room for a via here: {}", self.describe_clash(&c)));
        }
        self.fix();
        let w = &self.ix.world.layers;
        let via = NewVia { at, diameter: self.via.0, hole: self.via.1, from: w[0], to: w[w.len() - 1] };
        if !there {
            self.vias.push(via.clone());
        }
        self.layer = next;
        if self.opts.width.is_none()
            && let Some(wd) = self.ix.world.width_on(&self.infos[next], next)
        {
            self.width = wd;
        }
        Ok(via)
    }

    /// Everything so far, as it would be committed now.
    pub fn proposal(&self) -> Proposal {
        let l = |i: usize| self.ix.world.layers[i];
        let mut p = Proposal { net: self.net, tracks: vec![], arcs: vec![], vias: self.vias.clone(), moved: vec![], blocked: self.head.blocked.clone(), reached: self.head.reached, end: self.head.end, layer: l(self.layer) };
        for (layer, width, piece) in self.fixed.iter().copied().chain(self.head.pieces.iter().map(|x| (self.layer, self.width, *x))) {
            match piece {
                Piece::Line(a, b) => p.tracks.push(Seg { layer: l(layer), a, b, width }),
                Piece::Arc(arc) => p.arcs.push(ArcSeg { layer: l(layer), arc, width }),
            }
        }
        let mut moved = self.moved.clone();
        moved.extend(self.head.moved.clone());
        p.moved = moved.list.into_iter().skip(self.sent).map(|(_, m)| m).collect();
        p
    }

    /// Finish: keep the head, remove corners that are not needed, and return the changes.
    pub fn commit(mut self) -> Changes {
        self.finish()
    }

    /// As [`InteractiveRoute::commit`], keeping the router for [`InteractiveRoute::restart`].
    pub fn finish(&mut self) -> Changes {
        self.fix();
        if !self.opts.corner.arcs() && self.opts.mode != Mode::Ignore {
            self.gloss_fixed();
        }
        let mut p = self.proposal();
        p.blocked.clear();
        p
    }

    /// Start another route from a point of the same board: making the index is what costs, and
    /// one serves any number of routes. Apply what [`InteractiveRoute::finish`] returned and pass
    /// the new copper to [`InteractiveRoute::lay`] first. What was moved stays where it was put.
    pub fn restart(&mut self, from: Point, layer: Layer, opts: Options) -> Result<(), String> {
        let l = self.ix.world.layer_pos(layer).ok_or_else(|| format!("{layer:?} is not a copper layer of this board"))?;
        signal(&self.board, layer)?;
        let net = opts.net.or_else(|| net_at(&self.ix, from, l));
        let Sizes { infos, via, via_info, width } = Sizes::of(&self.ix, &self.board, &opts, net, l);
        (self.opts, self.net, self.layer, self.infos, self.via, self.via_info, self.width) = (opts, net, l, infos, via, via_info, width);
        self.anchor = from;
        self.head = Head { end: from, reached: true, ..Default::default() };
        self.sent = self.moved.list.len();
        self.fixed.clear();
        self.vias.clear();
        self.points.clear();
        Ok(())
    }

    /// Tracks and arcs that are on the board now and were not when the index was made.
    pub fn lay<'a>(&mut self, items: impl Iterator<Item = &'a pcb::Item>) {
        for it in items {
            let (layer, lines, width): (Layer, Vec<(Point, Point)>, Coord) = match &it.kind {
                pcb::Kind::Track { layer, a, b, width } => (*layer, vec![(*a, *b)], *width),
                pcb::Kind::Arc { layer, arc, width } => (*layer, arc.flatten(ARC_TOLERANCE).windows(2).map(|w| (w[0], w[1])).collect(), *width),
                _ => continue,
            };
            let at = self.ix.world.layer_pos(layer);
            let info = self.ix.world.info(&self.board, ObjectKind::Track, it.net, at, None);
            self.laid.extend(lines.into_iter().map(|(a, b)| Wall { layer: at, shape: Shape::capsule(a, b, width), info: info.clone(), net: it.net }));
        }
    }

    /// Abandon the route; nothing changes.
    pub fn cancel(self) {}

    fn describe(&self, k: Key, walls: &[Wall]) -> String {
        match k {
            Key::Ob(i) => {
                let ob = &self.ix.obs[i];
                let Some(key) = &ob.key else { return "the board edge".into() };
                let name = coppercraft_drc::names::brief(&self.board, key);
                // A pad's name leaves out its net, which says which route is in the way.
                match ob.net.and_then(|n| self.board.net_name(n)) {
                    Some(n) if matches!(key, ItemRef::Pad { .. }) => format!("{name} ({n})"),
                    _ => name,
                }
            }
            Key::Wall(i) => {
                let layer = walls[i].layer.map(|l| self.ix.world.layers[l].title(self.board.stack.copper_count().max(2)));
                format!("moved copper on {}", layer.unwrap_or_else(|| "every layer".into()))
            }
        }
    }

    /// A field that also keeps the room of the pair halves in `self.pair_gaps`.
    pub(crate) fn field<'a>(&'a self, layer: usize, width: Coord, info: &'a Info, net: Option<NetId>, skip: &'a dyn Fn(&Ob) -> bool, walls: &'a [Wall]) -> Field<'a> {
        let mut f = Field::new(&self.ix, layer, width, info, net, skip, walls);
        f.pairs = &self.pair_gaps;
        f
    }

    /// Walls for copper already pushed aside, and laid.
    fn walls_of(&self, moved: &Pushed) -> Vec<Wall> {
        let mut out = self.laid.clone();
        for (items, m) in &moved.list {
            let Some(&src) = items.first() else { continue };
            let Some(info) = self.info_of(src) else { continue };
            let net = self.board.items[src].net;
            match m {
                Moved::Line { layer, width, path, .. } => {
                    let l = self.ix.world.layer_pos(*layer);
                    for w in path.windows(2) {
                        out.push(Wall { layer: l, shape: Shape::capsule(w[0], w[1], *width), info: info.clone(), net });
                    }
                }
                Moved::Via { at, .. } => {
                    if let pcb::Kind::Via(v) = &self.board.items[src].kind {
                        out.push(Wall { layer: None, shape: Shape::capsule(*at, *at, v.diameter), info, net });
                    }
                }
            }
        }
        out
    }

    /// Walls for our own copper: the fixed route, a head path on our layer, and our vias.
    fn own_walls(&self, head: &[Point]) -> Vec<Wall> {
        let mut out = vec![];
        let mut add = |l: usize, width: Coord, a: Point, b: Point| out.push(Wall { layer: Some(l), shape: Shape::capsule(a, b, width), info: self.infos[l].clone(), net: self.net });
        for (l, width, p) in &self.fixed {
            match p {
                Piece::Line(a, b) => add(*l, *width, *a, *b),
                Piece::Arc(arc) => arc.flatten(1000).windows(2).for_each(|w| add(*l, *width, w[0], w[1])),
            }
        }
        for w in head.windows(2) {
            add(self.layer, self.width, w[0], w[1]);
        }
        for v in &self.vias {
            out.push(Wall { layer: None, shape: Shape::capsule(v.at, v.at, v.diameter), info: self.via_info.clone(), net: self.net });
        }
        out
    }

    fn keys(&self, ks: &[Key]) -> Vec<ItemRef> {
        let mut out: Vec<ItemRef> = vec![];
        for k in ks {
            if let Key::Ob(i) = k
                && let Some(r) = &self.ix.obs[*i].key
                && !out.contains(r)
            {
                out.push(r.clone());
            }
        }
        out
    }

    fn plan(&self, p: Point) -> Head {
        if self.opts.mode == Mode::Shove {
            return self.plan_shove(p);
        }
        let around = self.plan_mode(p);
        if self.opts.mode != Mode::HugPush || around.reached {
            return around;
        }
        let pushed = self.plan_shove(p);
        if pushed.reached || pushed.end.distance(p) < around.end.distance(p) { pushed } else { around }
    }

    fn plan_mode(&self, p: Point) -> Head {
        let corner = self.opts.corner;
        let walls = self.walls_of(&self.moved);
        let skip = |o: &Ob| o.src.is_some_and(|s| self.moved.items.contains(&s));
        let f = Field::new(&self.ix, self.layer, self.width, &self.infos[self.layer], self.net, &skip, &walls);
        let found = match self.opts.mode {
            Mode::Ignore => {
                let paths = search::corner_paths(self.anchor, p, corner);
                let path = paths[usize::from(self.bend_swapped(p)).min(paths.len() - 1)].clone();
                let blockers = path.windows(2).flat_map(|w| f.hits(w[0], w[1])).collect();
                search::Found { path: search::dedup(path), reached: true, blockers }
            }
            Mode::Stop => {
                let found = search::stop(&f, self.anchor, p, corner, self.bend_swapped(p));
                // Carrying straight on is a preference: where it is in the way, the other bend.
                let other = (!found.reached && !self.flip).then(|| search::stop(&f, self.anchor, p, corner, !self.bend_swapped(p)));
                other.filter(|o| o.reached).unwrap_or(found)
            }
            _ => search::walk(&f, self.anchor, p, corner, self.bend_swapped(p)),
        };
        self.head_from(&f, &found, Pushed::default())
    }

    fn head_from(&self, f: &Field, found: &search::Found, moved: Pushed) -> Head {
        let end = *found.path.last().unwrap_or(&self.anchor);
        let pieces = if self.opts.corner.arcs() {
            // Ignoring obstacles, the arcs do too.
            let all = |_: &Ob| true;
            let open = Field::new(&self.ix, self.layer, self.width, &self.infos[self.layer], self.net, &all, &[]);
            let f = if self.opts.mode == Mode::Ignore { &open } else { f };
            search::fillet(f, &found.path, self.opts.arc_radius.unwrap_or(self.width * 4), 1000, &[])
        } else {
            found.path.windows(2).map(|w| Piece::Line(w[0], w[1])).collect()
        };
        Head { pieces, moved, blocked: self.keys(&found.blockers), reached: found.reached, end }
    }

    /// Remove corners from each same-layer run of the fixed route, against the board as moved.
    fn gloss_fixed(&mut self) {
        let walls = self.walls_of(&self.moved);
        let gone = self.moved.items.clone();
        let mut out: Vec<(usize, Coord, Piece)> = vec![];
        let mut i = 0;
        while i < self.fixed.len() {
            let (l, width) = (self.fixed[i].0, self.fixed[i].1);
            let mut j = i;
            let mut pts = vec![];
            while j < self.fixed.len() && (self.fixed[j].0, self.fixed[j].1) == (l, width) {
                let Piece::Line(a, b) = self.fixed[j].2 else { break };
                if pts.last() != Some(&a) {
                    pts.push(a);
                }
                pts.push(b);
                j += 1;
            }
            if j == i {
                out.push(self.fixed[i]);
                i += 1;
                continue;
            }
            let skip = |o: &Ob| o.src.is_some_and(|s| gone.contains(&s));
            let f = Field::new(&self.ix, l, width, &self.infos[l], self.net, &skip, &walls);
            // Only gloss a run that is clear as it stands (a stop or ignore head may not be).
            let ok = pts.windows(2).all(|w| f.clear(w[0], w[1]));
            let pts = if !ok {
                pts
            } else if self.opts.keep_points {
                // Gloss between the kept points only.
                let pts = search::dedup(pts);
                let mut out = vec![pts[0]];
                let mut from = 0;
                for k in 1..pts.len() {
                    if k + 1 == pts.len() || self.points.contains(&pts[k]) {
                        out.extend(search::gloss(&f, &pts[from..=k], self.opts.corner).into_iter().skip(1));
                        from = k;
                    }
                }
                out
            } else {
                search::gloss(&f, &search::dedup(pts), self.opts.corner)
            };
            out.extend(pts.windows(2).map(|w| (l, width, Piece::Line(w[0], w[1]))));
            i = j;
        }
        self.fixed = out;
    }
}

/// The way the one track or arc that ends at `at` on `layer` runs into it.
fn free_end(board: &Board, layer: Layer, at: Point) -> Option<Point> {
    let mut found = board.items.iter().filter_map(|it| match &it.kind {
        pcb::Kind::Track { layer: l, a, b, .. } if *l == layer && a != b && (*a == at || *b == at) => Some(at - if *a == at { *b } else { *a }),
        pcb::Kind::Arc { layer: l, arc, .. } if *l == layer && (arc.start_point() == at || arc.end_point() == at) => {
            let r = at - arc.centre;
            let along = pt(-r.y, r.x);
            Some(if along.dot(at - arc.mid_point()) >= 0 { along } else { pt(r.y, -r.x) })
        }
        _ => None,
    });
    let first = found.next();
    first.filter(|_| found.next().is_none())
}

fn is_pad(k: &ItemRef) -> bool {
    matches!(k, ItemRef::Pad { .. })
}
