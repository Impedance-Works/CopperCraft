//! Interactive routing of a differential pair: [`InteractivePair`] steers both tracks from one
//! centreline as [`InteractiveRoute`] steers one track. The pair is walked as one fat track (two
//! widths and the gap) and each track set to its side of it, so the gap holds through every
//! corner; [`crate::pair_lead`] brings the two together from pads, vias or unfinished ends. A
//! click is a corner, a layer change drops a pair of vias, and every click can be taken back.

use crate::pair::{coupled_gap, limits, max_uncoupled, profile_of, rules_with};
use crate::pair_gap::{Line, asked, of_items, of_pieces};
use crate::pair_lead::{Lead, Toward};
use coppercraft_drc::world::copper_layers;
use crate::pair_ends::{Miss, OwnEnd, ends_at, layer_title, mid, laid, near_ends, near_pair, net_at, own_ends, pad_net};
use crate::pair_steer::{CLICK, MOVE};
use crate::pair_style::first_via;
use crate::search::{self, Piece};
use crate::{ArcSeg, Corner, InteractiveRoute, ItemRef, Mode, NewVia, Options, Pair, PairEnd, PairRules, Proposal, Pushed, Ready, Seg, Start, pairs};
use coppercraft_drc::Info;
use coppercraft_geom::{Coord, Point};
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use coppercraft_model::rules::ObjectKind;
use serde::Serialize;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// How a pair is routed; the sizes default to the pair's rules on each layer.
#[derive(Debug, Clone, Default)]
pub struct SteerOptions {
    pub mode: Mode,
    pub corner: Corner,
    pub width: Option<Coord>,
    pub gap: Option<Coord>,
    /// Via (diameter, hole).
    pub via: Option<(Coord, Coord)>,
    /// Centre to centre distance of the two vias of a layer change; default as close as the rules allow.
    pub via_spacing: Option<Coord>,
    /// How far from its pads the pair comes together, at least; default as near as there is room.
    pub gather: Option<Coord>,
    pub arc_radius: Option<Coord>,
    /// A ground via beside each via of a layer change.
    pub ground_vias: bool,
    /// Each leg after the first carries straight on from the last where it can, and a flip is for
    /// the next corner only, as routing by mouse does.
    pub straight_on: bool,
}

/// Where a pair starts.
#[derive(Debug, Clone, PartialEq)]
pub enum PairStart {
    /// On a pad, via or unfinished track of either net; the partner is the nearest of the other net.
    At(Point),
    Pads(PairEnd),
}

/// What the readout by the cursor shows. The lengths and the part apart count all routed copper of
/// the two nets, as DRC does.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PairNumbers {
    pub width: Coord,
    pub gap: Coord,
    pub pos_length: Coord,
    pub neg_length: Coord,
    pub difference: Coord,
    /// The most the lengths may differ.
    pub tolerance: Option<Coord>,
    /// How far the two run further apart than the pair may, at pads and vias.
    pub apart: Coord,
    pub apart_limit: Option<Coord>,
    /// What this width and gap give on this layer, ohms.
    pub impedance: Option<f64>,
    pub target: Option<f64>,
}

/// What a steered pair would add and move.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PairProposal {
    /// The positive track's copper, with everything the pair pushed aside.
    pub pos: Proposal,
    pub neg: Proposal,
    /// Ground vias beside the pair's vias.
    pub ground: Option<Proposal>,
    pub blocked: Vec<ItemRef>,
    /// The head reached the cursor.
    pub reached: bool,
    /// Where the centreline ends.
    pub end: Point,
    /// Where the two tracks start, positive first.
    pub starts: [Point; 2],
    pub start_layer: Layer,
    /// Where the two tracks end, positive first, without the head.
    pub ends: [Point; 2],
    /// It ends on copper of the pair: there is nothing more to route.
    pub finished: bool,
    pub layer: Layer,
    /// Where the two tracks run apart, at pads and vias (to mark).
    pub apart: Vec<Seg>,
    pub numbers: PairNumbers,
}

impl PairProposal {
    fn parts(&self) -> impl Iterator<Item = &Proposal> {
        [Some(&self.pos), Some(&self.neg), self.ground.as_ref()].into_iter().flatten()
    }
    pub fn ids_needed(&self) -> usize {
        self.parts().map(Proposal::ids_needed).sum()
    }
    /// Add the pair to a board and move what was pushed; returns the new item ids.
    pub fn apply(&self, board: &mut Board, ids: &mut impl Iterator<Item = Id>) -> Vec<Id> {
        self.parts().flat_map(|p| p.apply(board, ids)).collect()
    }
    /// Nothing would be added.
    pub fn is_empty(&self) -> bool {
        self.parts().all(|p| p.tracks.is_empty() && p.arcs.is_empty() && p.vias.is_empty())
    }
}

/// The pair on one layer at one width and gap: out of its ends, along the centreline, and into
/// what it finishes on.
#[derive(Debug, Clone, Default)]
pub(crate) struct Run {
    pub layer: usize,
    pub width: Coord,
    pub gap: Coord,
    /// The radius of its corners when they are arcs. What was laid keeps its own.
    pub round: Option<Coord>,
    /// Corners of the centreline that stay sharp: an arc there would run into something.
    pub sharp: Vec<Point>,
    /// Where the two tracks start, positive first.
    pub ends: [Point; 2],
    pub lead: Option<Lead>,
    /// The centreline, from the lead's `g`.
    pub centre: Vec<Point>,
    /// The positive track is on the left.
    pub left: bool,
    pub tail: Option<Lead>,
    /// Instead of a pair: each track on its own, between ends too near for the two to come together.
    pub alone: Option<[Vec<Point>; 2]>,
}

impl Run {
    /// On the same layer, with the same sizes and corners.
    pub fn alike(&self, o: &Run) -> bool {
        (self.layer, self.width, self.gap, self.round) == (o.layer, o.width, o.gap, o.round)
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Head {
    pub run: Run,
    pub moved: Pushed,
    pub blocked: Vec<ItemRef>,
    pub reached: bool,
    /// The head ends on copper of the pair.
    pub lands: bool,
    pub end: Point,
    /// It starts this many clicks back: the pair could not get on from the last.
    pub back: usize,
    /// It might have got further, but the move had looked at as much as one move may.
    pub cut: bool,
}

/// What a click keeps.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    pub runs: Vec<Run>,
    pub run: Run,
    pub vias: [Vec<NewVia>; 2],
    pub ground: Vec<NewVia>,
    pub moved: Pushed,
    pub end: Point,
    pub done: bool,
    /// The cursor when the vias this layer starts on were dropped.
    pub dropped: Option<Point>,
}

/// Where the head goes.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Goal {
    At(Point),
    Ends([Point; 2]),
}

/// What [`coppercraft_drc::net_length`] reads of `net`: its copper, its pads and the stack.
fn only_net(board: &Board, net: NetId) -> Board {
    let on_it = |i: &pcb::Item| matches!(&i.kind, pcb::Kind::Pad(p) if p.net.or(i.net) == Some(net)) || i.net == Some(net);
    let mut components = board.components.clone();
    components.retain(|c| c.footprint.items.iter().any(&on_it));
    for c in &mut components {
        c.footprint.items.retain(|i| on_it(i));
    }
    Board {
        stack: board.stack.clone(),
        stripped: board.stripped.clone(),
        items: board.items.iter().filter(|i| on_it(i)).cloned().collect(),
        components,
        ..Default::default()
    }
}

/// Leads worked out before, by everything they depend on.
pub(crate) type LeadKey = ([Point; 2], [Coord; 4], Option<Toward>, bool, u64, Vec<usize>);

/// What the rules ask of the pair on one layer. The board does not change while it is routed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asks {
    rules: PairRules,
    /// The least gap between the two tracks, as DRC wants it.
    pub least: Coord,
    /// The gap DRC holds the two tracks to where they run side by side; 0 for none.
    pub apart: Coord,
    coupled: Coord,
    uncoupled: Option<Coord>,
}

/// One differential pair being routed.
pub struct InteractivePair {
    /// The board, its obstacles and what was pushed; its net is the positive one.
    pub(crate) r: InteractiveRoute,
    pub(crate) pair: Pair,
    pub(crate) opts: SteerOptions,
    pub(crate) neg_infos: Vec<Info>,
    /// By layer, looked up when it is first routed on.
    asks: Vec<OnceCell<Asks>>,
    pub(crate) via_infos: [Info; 2],
    pub(crate) via: (Coord, Coord),
    pub(crate) own: Vec<OwnEnd>,
    /// The layer, width and gap of the unfinished tracks it carries on.
    carried: Option<(usize, Coord, Coord)>,
    /// The way the tracks the pair carries on from run into the start, when it starts on two free
    /// ends going the same way.
    lead: Option<Point>,
    /// Items of the pair's nets, which are never pushed.
    pub(crate) own_items: HashSet<usize>,
    /// The tracks each of the two nets has on the layer now: the board's, and the runs before this one.
    pub(crate) laid: [Vec<Line>; 2],
    /// A board with only one net's copper and pads for each net, for the numbers.
    before: [Board; 2],
    pub(crate) st: State,
    pub(crate) undo: Vec<State>,
    pub(crate) head: Head,
    pub(crate) cursor: Option<Point>,
    pub(crate) cache: RefCell<HashMap<LeadKey, Rc<Vec<Lead>>>>,
    /// Runs so far that were found clear, by their copper and what stood around it.
    pub(crate) placed: RefCell<HashMap<u64, [Vec<Point>; 2]>>,
    /// Obstacles the searches of this move may still measure.
    pub(crate) work: Cell<usize>,
    /// How often more is allowed to finish what was begun when the limit is reached, and how much.
    pub(crate) grace: Cell<(u8, usize)>,
    /// How much the ways out of pads may still look at before that counts as part of the move.
    pub(crate) aside: Cell<usize>,
    /// What is left of [`crate::pair_steer::PRESS`] for this layer change.
    pub(crate) press: usize,
    /// The flag that tells finding its own way to stop.
    pub(crate) stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

/// Where to start a pair for a click at `p` that may miss by `slack`: one of the ends of the pair
/// with copper under `p`, else of the nearest, on a layer that is `shown`.
pub fn pair_start_near(board: &Board, p: Point, slack: Coord, shown: &dyn Fn(Layer) -> bool) -> Option<Point> {
    // The layers alone: a click must not wait for a second router, or for the rules.
    let layers = copper_layers(board);
    let seen = |l: usize| shown(layers[l]);
    near_pair(board, &layers, &pairs(board), p, None, slack as f64, &seen).map(|(_, (ends, _))| ends[0])
}

/// The way both tracks on `layer` run into `ends`, when each end is the free end of a track and
/// the two go the same way.
fn lead(board: &Board, own: &[OwnEnd], layer: Layer, ends: [Point; 2]) -> Option<Point> {
    let track_end = |at: Point| !own.iter().any(|o| o.at == at && o.kind < 2);
    let way = |at: Point| crate::free_end(board, layer, at).filter(|_| track_end(at));
    let (u, v) = (way(ends[0])?, way(ends[1])?);
    let (ux, uy, vx, vy) = (u.x as f64, u.y as f64, v.x as f64, v.y as f64);
    let same = (ux * vy - uy * vx).abs() <= 0.02 * ux.hypot(uy) * vx.hypot(vy);
    (same && ux * vx + uy * vy > 0.0).then_some(u)
}

/// The pair at `from`, its two ends there and the layer it starts on.
fn begin(on: &Ready, from: &PairStart, layer: Option<Layer>) -> Result<(Pair, [Point; 2], usize), String> {
    let Ready { board, ix, .. } = on;
    let all = pairs(board);
    let first = layer.unwrap_or(ix.world.layers[0]);
    ix.world.layer_pos(first).ok_or_else(|| format!("{first:?} is not a copper layer of this board"))?;
    crate::signal(board, first)?;
    let want = layer.and_then(|l| ix.world.layer_pos(l));
    let (pair, ends, there) = match from {
        PairStart::Pads(e) => {
            let nets = [&e.pos, &e.neg].map(|p| pad_net(board, p));
            let (p, n) = (nets[0].clone()?, nets[1].clone()?);
            let pair = all.into_iter().find(|x| [x.pos, x.neg] == [p, n] || [x.neg, x.pos] == [p, n]);
            let pair = pair.ok_or_else(|| format!("{} and {} are not the two nets of a differential pair (name the nets like USB_P and USB_N, or make the pair in the Differential Pairs Editor)", e.pos, e.neg))?;
            let own = own_ends(board, &ix.world.layers, &pair);
            let find = |r: &str| own.iter().find(|o| o.kind == 0 && o.part.as_deref() == Some(r)).cloned().ok_or_else(|| format!("{r} has no copper"));
            let (a, b) = if pair.pos == p { (find(&e.pos)?, find(&e.neg)?) } else { (find(&e.neg)?, find(&e.pos)?) };
            if let (Some(x), Some(y)) = (a.layer, b.layer)
                && x != y
            {
                return Err(Miss::Split(Box::new([a, b])).say(board, ix, &pair));
            }
            (pair, [a.at, b.at], a.layer.or(b.layer))
        }
        // On the ends or between them; else anywhere on the copper, or why not.
        PairStart::At(p) => match near_pair(board, &ix.world.layers, &all, *p, want, 0.0, &|_| true) {
            Some((pair, (ends, on))) => (pair, ends, on),
            None => {
                let net = net_at(ix, *p, want, &all.iter().flat_map(|x| [x.pos, x.neg]).collect()).ok_or("no copper here: start on a pad, a via or the end of a track of the pair")?;
                let name = board.net_name(net).unwrap_or("?");
                let pair = all.into_iter().find(|x| x.pos == net || x.neg == net).ok_or_else(|| format!("net {name} is not part of a differential pair (name the two nets like USB_P and USB_N, or make the pair in the Differential Pairs Editor)"))?;
                let own = own_ends(board, &ix.world.layers, &pair);
                let (ends, on) = ends_at(&own, *p, want, true).map_err(|m| m.say(board, ix, &pair))?;
                (pair, ends, on)
            }
        },
    };
    if let (Some(w), Some(o)) = (want, there)
        && w != o
    {
        return Err(format!("the start is on {}, not {} (start on that layer, and change layer with a pair of vias)", layer_title(board, ix, o), layer_title(board, ix, w)));
    }
    let layer = there.or(want).unwrap_or(0);
    crate::signal(board, ix.world.layers[layer])?;
    Ok((pair, ends, layer))
}

impl InteractivePair {
    /// Start on `from`, on `layer` (default: the layer of what is there).
    pub fn start(board: &Board, from: &PairStart, layer: Option<Layer>, opts: SteerOptions) -> Result<InteractivePair, String> {
        InteractivePair::start_on(&mut Some(Ready::new(board)), from, layer, opts)
    }

    /// [`InteractivePair::start`] on a board made ready before. It takes `ready`, and gives it back
    /// when the pair cannot start there.
    pub fn start_on(ready: &mut Option<Ready>, from: &PairStart, layer: Option<Layer>, opts: SteerOptions) -> Result<InteractivePair, String> {
        let have = ready.take().ok_or("no board to route on")?;
        let (pair, ends, on) = match begin(&have, from, layer) {
            Ok(begun) => begun,
            Err(why) => {
                *ready = Some(have);
                return Err(why);
            }
        };
        let r = InteractiveRoute::start_on(have, Start::Point(Point::default()), layer, Options { mode: opts.mode, corner: opts.corner, via: opts.via, ..Default::default() })?;
        let p = InteractivePair::on(r, pair, ends, on, opts);
        if let Err(why) = p.allows(p.opts.gap).and_then(|()| p.far_enough(on)) {
            *ready = Some(p.r.into_ready());
            return Err(why);
        }
        Ok(p)
    }

    /// Have finding its own way stop when `flag` is set.
    pub fn stop_when(&mut self, flag: std::sync::Arc<std::sync::atomic::AtomicBool>) {
        self.stop = Some(flag);
    }

    /// Refuse tracks closer than the clearance: no more of them can be laid, so say so rather than
    /// show nothing.
    fn far_enough(&self, layer: usize) -> Result<(), String> {
        let close = self.carried.map(|c| c.2).filter(|g| self.opts.gap.is_none() && *g < self.min_gap(layer));
        close.map_or(Ok(()), |g| Err(format!("the tracks there are {}mm apart, below the {}mm clearance between the two nets of {}: change the clearance rule, or take them up and route them again", g as f64 / 1e6, self.min_gap(layer) as f64 / 1e6, self.pair.name)))
    }

    fn on(mut r: InteractiveRoute, pair: Pair, ends: [Point; 2], layer: usize, opts: SteerOptions) -> InteractivePair {
        let n = r.ix.world.layers.len();
        let infos = |net: NetId| -> Vec<Info> { (0..n).map(|l| r.ix.world.info(&r.board, ObjectKind::Track, Some(net), Some(l), None)).collect() };
        let (pos_infos, neg_infos) = (infos(pair.pos), infos(pair.neg));
        let via = opts.via.unwrap_or_else(|| first_via(&r, &pair));
        let via_infos = [pair.pos, pair.neg].map(|net| r.ix.world.info(&r.board, ObjectKind::Via, Some(net), None, Some(via.1)));
        (r.net, r.infos, r.layer) = (Some(pair.pos), pos_infos, layer);
        let own = own_ends(&r.board, &r.ix.world.layers, &pair);
        let mine = |it: &pcb::Item| it.net == Some(pair.pos) || it.net == Some(pair.neg);
        let own_items = r.board.items.iter().enumerate().filter(|(_, it)| mine(it)).map(|(i, _)| i).collect();
        let before = [pair.pos, pair.neg].map(|net| only_net(&r.board, net));
        let mid = mid(ends);
        let mut p = InteractivePair { r, pair, opts, neg_infos, asks: vec![OnceCell::new(); n], via_infos, via, own, carried: None, lead: None, own_items, laid: Default::default(), before, st: State { end: mid, ..Default::default() }, undo: vec![], head: Head::default(), cursor: None, cache: RefCell::default(), placed: RefCell::default(), work: Cell::default(), grace: Cell::default(), aside: Cell::default(), press: 0, stop: None };
        p.carried = laid(&p.r.board, &p.pair, ends).map(|(w, g)| (layer, w, g));
        p.lead = lead(&p.r.board, &p.own, p.r.ix.world.layers[layer], ends);
        p.open(layer, ends);
        p
    }

    /// A new run from `ends` on `layer`, at the sizes asked for or the rules' there.
    pub(crate) fn open(&mut self, layer: usize, ends: [Point; 2]) {
        let (width, gap, round) = self.wanted(layer);
        self.st.run = Run { layer, width, gap, round, ends, ..Default::default() };
        self.settle();
    }

    /// Go to another state, with what it had pushed.
    pub(crate) fn stand(&mut self, st: State) {
        self.r.moved = st.moved.clone();
        self.st = st;
        self.r.pair_holes = self.own_holes();
    }

    /// Bring the engine underneath in line with the state, and forget the head.
    pub(crate) fn settle(&mut self) {
        let run = &self.st.run;
        self.r.layer = run.layer;
        self.r.width = 2 * run.width + run.gap;
        self.r.moved = self.st.moved.clone();
        self.r.pair_holes = self.own_holes();
        self.r.opts.corner = self.opts.corner;
        // What was placed or pushed since is in the way of new leads.
        self.cache.borrow_mut().clear();
        self.aside.set(crate::pair_steer::ASIDE);
        self.placed.borrow_mut().clear();
        self.laid = self.laid_now();
        self.head = self.rest();
    }

    fn laid_now(&self) -> [Vec<Line>; 2] {
        let layer = self.st.run.layer;
        let mut out = [self.pair.pos, self.pair.neg].map(|net| of_items(self.own_items.iter().map(|&i| &*self.r.board.items[i]), net, self.r.ix.world.layers[layer]));
        for run in self.st.runs.iter().filter(|r| r.layer == layer) {
            for (o, side) in out.iter_mut().zip(self.pieces(run).unwrap_or_default()) {
                o.extend(of_pieces(&side, run.width));
            }
        }
        out
    }

    pub(crate) fn sizes(&self, layer: usize) -> (Coord, Coord) {
        let rules = self.asks(layer).rules;
        let had = self.carried.filter(|c| c.0 == layer);
        let width = self.opts.width.unwrap_or(had.map_or(rules.width, |c| c.1));
        let gap = self.opts.gap.unwrap_or(had.map_or(rules.gap, |c| c.2));
        (width.max(1), gap.max(self.min_gap(layer)))
    }

    pub(crate) fn asks(&self, l: usize) -> &Asks {
        self.asks[l].get_or_init(|| {
            let (w, b, pair) = (&self.r.ix.world, &self.r.board, &self.pair);
            Asks { rules: rules_with(w, b, pair, l), least: limits(w, b, pair, l).1.0, apart: asked(w, b, pair.pos, l), coupled: coupled_gap(w, b, pair, l), uncoupled: max_uncoupled(w, b, pair, l) }
        })
    }

    /// The clearance the rules ask between the two tracks.
    pub(crate) fn min_gap(&self, layer: usize) -> Coord {
        self.r.ix.world.clearance(&self.r.infos[layer], &self.neg_infos[layer])
    }

    pub fn pair(&self) -> &Pair {
        &self.pair
    }
    pub fn options(&self) -> &SteerOptions {
        &self.opts
    }
    pub fn layer(&self) -> Layer {
        self.r.layer()
    }
    /// The width and gap the pair is routed with here.
    pub fn size(&self) -> (Coord, Coord) {
        (self.st.run.width, self.st.run.gap)
    }
    /// Via (diameter, hole) of a layer change.
    pub fn via(&self) -> (Coord, Coord) {
        self.via
    }
    /// The smallest, preferred and largest via (diameter, hole) the rules allow, and widths here.
    pub fn via_limits(&self) -> [(Option<Coord>, Option<Coord>); 3] {
        self.r.via_limits()
    }
    pub fn width_limits(&self) -> [Option<Coord>; 3] {
        self.r.width_limits()
    }
    /// The width and gap the pair's rule or impedance profile gives on this layer.
    pub fn rules(&self) -> PairRules {
        self.asks(self.st.run.layer).rules
    }
    pub fn flipped(&self) -> bool {
        self.r.flip
    }
    /// The pair ends on copper of its own: there is nothing more to route.
    pub fn finished(&self) -> bool {
        self.st.done
    }
    /// Where the two tracks finish, positive first, when the pair is taken to its pad, via or open end at `p`.
    pub fn lands_at(&self, p: Point) -> Option<[Point; 2]> {
        let layer = Some(self.st.run.layer);
        let on = ends_at(&self.own, p, layer, false).ok();
        on.or_else(|| near_ends(&self.own, p, layer, 0.0).map(|n| n.1)).map(|(ends, _)| ends)
    }
    /// The centreline's clicked end, where the head starts.
    pub fn anchor(&self) -> Point {
        self.st.end
    }
    /// The centreline's corners, with the head's.
    pub fn corners(&self) -> Vec<Point> {
        let middle = |r: &Run| {
            let inside = 1..r.centre.len().saturating_sub(1);
            r.centre.get(inside).unwrap_or_default().to_vec()
        };
        self.st.runs.iter().flat_map(middle).chain(middle(&self.head.run)).collect()
    }

    /// The way the centreline runs into [`InteractivePair::anchor`], through a layer change too;
    /// before anything is laid, the way of the tracks it carries on from.
    pub fn heading(&self) -> Option<Point> {
        self.st.runs.iter().chain([&self.st.run]).rev().find_map(|r| {
            let n = r.centre.len();
            (n >= 2).then(|| r.centre[n - 1] - r.centre[n - 2])
        }).or(self.lead)
    }

    /// Whether the head's one bend from `a` to `b` is the second way round.
    pub(crate) fn bend_swapped(&self, a: Point, b: Point) -> bool {
        let way = self.heading().filter(|_| self.opts.straight_on);
        way.is_some_and(|h| search::second_is_straighter(h, a, b, self.opts.corner)) != self.r.flip
    }

    /// Swap which end of a one-bend head gets the bend.
    pub fn flip_corner(&mut self) {
        self.r.flip = !self.r.flip;
    }

    /// Propose the pair from its last corner to `p`; over copper of the pair it finishes there.
    pub fn move_to(&mut self, p: Point) -> PairProposal {
        self.cursor = Some(p);
        if !self.st.done {
            self.head = self.plan_back(self.goal(p), MOVE);
        }
        self.proposal()
    }

    /// As [`InteractivePair::move_to`] before a click or a layer change. What comes out depends only
    /// on the clicks and settings so far, not on where the cursor went between them, so the same
    /// stops give the same pair again.
    pub fn aim(&mut self, p: Point) -> PairProposal {
        self.r.ix.forget();
        self.settle();
        self.move_to(p);
        if self.head.cut {
            self.head = self.plan_back(self.goal(p), CLICK);
            self.head.cut = false;
        }
        self.proposal()
    }
    /// Where the head goes; None just after a layer change.
    pub fn cursor(&self) -> Option<Point> {
        self.cursor
    }

    /// Keep the proposed head (a click). False when there was nothing to keep. A head that only fell
    /// short because a move may not take longer is looked for again first.
    pub fn fix(&mut self) -> bool {
        if let Some(p) = self.cursor.filter(|_| self.head.cut && !self.st.done) {
            self.head = self.plan_back(self.goal(p), CLICK);
        }
        self.take_back();
        let head = std::mem::take(&mut self.head);
        let same = head.run.centre == self.st.run.centre && head.run.sharp == self.st.run.sharp && head.run.alone.is_none();
        if self.st.done || same {
            self.settle();
            return false;
        }
        self.undo.push(self.st.clone());
        self.keep(head);
        // Space was for that piece: the next one carries straight on again.
        self.r.flip &= !self.opts.straight_on;
        true
    }

    /// Go back to the click the head starts at.
    pub(crate) fn take_back(&mut self) {
        for _ in 0..std::mem::take(&mut self.head.back) {
            let st = self.undo.pop().unwrap_or_default();
            self.stand(st);
        }
    }

    pub(crate) fn keep(&mut self, head: Head) {
        self.st.moved.extend(head.moved);
        self.st.end = head.end;
        self.st.run = head.run;
        if head.lands {
            let run = self.st.run.clone();
            self.st.runs.push(run);
            self.st.run = Run { layer: self.st.run.layer, width: self.st.run.width, gap: self.st.run.gap, ..Default::default() };
            self.st.done = true;
        }
        self.settle();
    }

    /// Take the last click (or layer change) back. False when there is none. A width, gap or corner
    /// style chosen since stays.
    pub fn back(&mut self) -> bool {
        let Some(st) = self.undo.pop() else { return false };
        self.st = st;
        self.settle();
        self.restyle();
        true
    }
    /// How many clicks and layer changes [`InteractivePair::back`] can take back.
    pub fn depth(&self) -> usize {
        self.undo.len()
    }
    /// The signal layer below this one, the top after the last. Planes are not routed on.
    pub fn next_layer(&self) -> Layer {
        self.layer_by(1)
    }
    /// The signal layer above this one, the bottom before the first.
    pub fn previous_layer(&self) -> Layer {
        self.layer_by(self.r.ix.world.layers.len() - 1)
    }
    fn layer_by(&self, step: usize) -> Layer {
        let w = &self.r.ix.world.layers;
        let mut next = (1..w.len()).map(|k| w[(self.st.run.layer + k * step) % w.len()]);
        next.find(|&l| crate::signal(&self.r.board, l).is_ok()).unwrap_or(self.layer())
    }
    /// The head ends on copper of the pair, or the pair is finished: a click there ends it.
    pub fn landing(&self) -> bool {
        self.st.done || self.head.lands
    }
    /// Where the two tracks end now, positive first: a later route can start there.
    pub fn ends(&self) -> [Point; 2] {
        let run = if self.st.done { self.st.runs.last().unwrap_or(&self.st.run) } else { &self.st.run };
        match (&run.tail, &run.alone) {
            (Some(t), _) => [t.paths[0][0], t.paths[1][0]],
            (_, Some([a, b])) => [a, b].map(|p| p.last().copied().unwrap_or(self.st.end)),
            _ => self.run_ends(run).unwrap_or(run.ends),
        }
    }

    /// Everything so far with the head, as it would be committed now.
    pub fn proposal(&self) -> PairProposal {
        self.proposal_with(&self.head)
    }

    /// What was clicked, without the head.
    pub fn placed(&self) -> PairProposal {
        self.proposal_with(&self.rest())
    }

    /// The head of a pair that has not moved since the last click.
    pub(crate) fn rest(&self) -> Head {
        Head { run: self.st.run.clone(), end: self.st.end, reached: true, ..Default::default() }
    }

    fn proposal_with(&self, head: &Head) -> PairProposal {
        let blank = |net| Proposal { net: Some(net), tracks: vec![], arcs: vec![], vias: vec![], moved: vec![], blocked: vec![], reached: true, end: head.end, layer: self.layer() };
        let (mut out, mut apart) = ([blank(self.pair.pos), blank(self.pair.neg)], vec![]);
        for run in self.st.runs.iter().chain([&head.run]) {
            let layer = self.r.ix.world.layers[run.layer];
            let Some(sides) = self.pieces(run) else { continue };
            for (o, list) in out.iter_mut().zip(sides) {
                for p in list {
                    match p {
                        Piece::Line(a, b) => o.tracks.push(Seg { layer, a, b, width: run.width }),
                        Piece::Arc(arc) => o.arcs.push(ArcSeg { layer, arc, width: run.width }),
                    }
                }
            }
            let loose = [&run.lead, &run.tail].into_iter().flatten().flat_map(|l| l.paths.iter()).chain(run.alone.iter().flatten());
            apart.extend(loose.flat_map(|p| p.windows(2)).map(|w| Seg { layer, a: w[0], b: w[1], width: run.width }));
        }
        let [mut pos, mut neg] = out;
        (pos.vias, neg.vias) = (self.st.vias[0].clone(), self.st.vias[1].clone());
        let from = if head.back == 0 { &self.st } else { &self.undo[self.undo.len() - head.back] };
        let mut moved = from.moved.clone();
        moved.extend(head.moved.clone());
        pos.moved = moved.list.into_iter().map(|(_, m)| m).collect();
        let ground = (!self.st.ground.is_empty()).then(|| Proposal { net: self.ground_net(), vias: self.st.ground.clone(), ..blank(self.pair.pos) });
        let numbers = self.numbers([&pos, &neg]);
        let first = self.st.runs.first().unwrap_or(&head.run);
        PairProposal { starts: first.ends, start_layer: self.r.ix.world.layers[first.layer], pos, neg, ground, blocked: head.blocked.clone(), reached: head.reached, end: head.end, ends: self.ends(), finished: self.st.done, layer: self.layer(), apart, numbers }
    }

    /// Finish with what was clicked, without the head.
    pub fn commit(mut self) -> PairProposal {
        self.settle();
        self.proposal()
    }

    fn numbers(&self, new: [&Proposal; 2]) -> PairNumbers {
        let w = &self.r.ix.world;
        let (width, gap) = self.size();
        let asks = self.asks(self.r.layer);
        let sides = [0, 1].map(|i| {
            let mut b = self.before[i].clone();
            Proposal { moved: vec![], ..new[i].clone() }.apply(&mut b, &mut std::iter::empty());
            b
        });
        let pos_pads = coppercraft_drc::net_pads(&sides[0], self.pair.pos);
        let neg_pads = coppercraft_drc::net_pads(&sides[1], self.pair.neg);
        let apart = coppercraft_drc::pair_apart_with_pads(&sides[0].items, &sides[1].items, &pos_pads, &neg_pads, &|l| w.layer_pos(l).map(|l| self.asks(l).coupled));
        let [p, n] = [0, 1].map(|i| coppercraft_drc::net_length(&sides[i], [self.pair.pos, self.pair.neg][i]));
        PairNumbers {
            width,
            gap,
            pos_length: p,
            neg_length: n,
            difference: (p - n).abs(),
            tolerance: asks.rules.tolerance,
            apart: apart[0].max(apart[1]),
            apart_limit: asks.uncoupled,
            impedance: coppercraft_model::impedance::pair_ohms(&w.stack, profile_of(w, &self.r.board, &self.pair, self.r.layer), self.layer(), width, gap),
            target: asks.rules.target,
        }
    }
}
