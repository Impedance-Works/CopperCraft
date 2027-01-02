//! Polygon pour (copper fill). A pour's fill is its outline, inside the board less the edge
//! clearance, with every copper object of another net cut away at the gap the Clearance rules ask
//! between it and the pour. Pads of the
//! pour's net join through thermal reliefs (or directly), same-net tracks and vias merge, necks
//! narrower than the minimum width are opened away and islands with no same-net copper dropped.
//! Units are integer nanometres, Y up.

mod apart;
mod book;
mod bury;
mod cross;
mod flat;
mod geo;
mod joined;
mod kept;
mod order;
mod plane;
mod rings;
mod stitch;
mod tiles;
pub use geo::added;
pub use joined::{fills_join, unjoined};
pub use kept::kept_off;
pub use order::{Blocked, Rivals, arrange, blocked, enclosed, inner_first, place, place_at, rivals, set_orders, smallest_first, touched, unblock};
pub use plane::{claim_order, plane_relief, resplit};
pub use rings::{Holed, Rings, rings_on_planes};
pub use coppercraft_model::outline::loops;

use coppercraft_geom::{Coord, Point, Polygon, mil, mm, on_one_line};
use coppercraft_model::{Id, Project};
use coppercraft_model::pcb::{Board, Component, Item, Kind, Layer, PourConnect, PourSettings, Rule, RuleKind};
use coppercraft_shapes::Copper;
use coppercraft_model::rules::{ObjectKind, board_wide, of_kind, values::{ConnectStyle, Joins, PolygonConnect, RuleValues}};
use apart::Before;
use book::{Book, Edges};
use flat::{Cu, Role};
use geo::{Contour, Shapes};
use i_overlay::core::overlay_rule::OverlayRule;
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

/// How a same-net pad or via joins the pour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Connect {
    /// The pour flows straight into the copper.
    Direct,
    /// An air gap around the copper bridged by spokes.
    Relief {
        spokes: u8,
        /// Angle of the first spoke from the pad's own axis: 0 puts spokes on the axes, 45 on the diagonals.
        angle: f64,
        conductor_width: Coord,
        air_gap: Coord,
    },
    /// Not connected: kept clear like copper of another net.
    None,
}

impl Connect {
    /// Altium's default polygon connect style: relief, 4 spokes at 90 degrees, 10 mil wide, 10 mil gap.
    pub fn altium_relief() -> Connect {
        Connect::Relief { spokes: 4, angle: 0.0, conductor_width: mil(10.0), air_gap: mil(10.0) }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Gap to copper of other nets where no scoped Clearance rule gives another. A pour's own
    /// clearance only widens what the rules ask.
    pub clearance: Coord,
    /// Gap to the board edge and board cutouts.
    pub edge_clearance: Coord,
    /// How pads of the pour's net connect.
    pub pads: Connect,
    /// How vias of the pour's net connect.
    pub vias: Connect,
    /// Copper narrower than this is removed (necks and slivers). Zero keeps everything.
    pub min_width: Coord,
    /// Drop fill pieces touching no copper of the pour's net. A pour with `remove_islands` off
    /// keeps them either way.
    pub remove_islands: bool,
    /// Largest error allowed when arcs and circles become straight edges. Obstacles are
    /// approximated from the outside, so the error never eats into a clearance.
    pub tolerance: Coord,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            clearance: mil(10.0),
            // Matches coppercraft-drc's default board edge check.
            edge_clearance: mm(0.3),
            pads: Connect::altium_relief(),
            vias: Connect::Direct,
            min_width: mil(5.0),
            remove_islands: true,
            tolerance: mm(0.005),
        }
    }
}

impl Settings {
    /// Defaults, overridden by the board's Clearance and PolygonConnect rules where it has them
    /// (of several, the board-wide one with the best priority). Each pour's BoardOutlineClearance
    /// rule is applied to it when it is poured.
    pub fn from_board(board: &Board) -> Settings {
        let mut s = Settings::default();
        use coppercraft_model::rules::board_wide;
        if let Some(gap) = board_wide(&board.rules, &RuleKind::Clearance).and_then(|r| r.length("GAP")) {
            s.clearance = gap.0;
        }
        if let Some(rule) = board_wide(&board.rules, &RuleKind::PolygonConnect).filter(|rule| rule.queries().0.is_all()) {
            s.pads = Connect::from_rule(rule, Joins::Pad, s.clearance);
        }
        s
    }
}

impl Connect {
    /// How the polygon connect `rule` joins `what`.
    fn from_rule(rule: &Rule, what: Joins, clearance: Coord) -> Connect {
        let p = PolygonConnect::of(rule, what);
        match p.style {
            Some(ConnectStyle::Direct) => Connect::Direct,
            Some(ConnectStyle::NoConnect) => Connect::None,
            _ => Connect::Relief {
                spokes: p.entries.map_or(4, |e| e.clamp(0, 255) as u8),
                angle: if p.angle.is_some_and(|a| (a - 45.0).abs() < 0.5) { 45.0 } else { 0.0 },
                conductor_width: p.conductor_width.map_or(clearance, |l| l.0),
                air_gap: p.air_gap.map_or(clearance, |l| l.0),
            },
        }
    }

    /// How `rule` joins `what` in a pour that joins others by `pour`, which says what the rule leaves out.
    fn over(rule: &Rule, what: Joins, pour: Connect, clearance: Coord) -> Connect {
        let p = PolygonConnect::of(rule, what);
        match (Connect::from_rule(rule, what, clearance), pour) {
            (Connect::Relief { .. }, Connect::Direct | Connect::None) if p.style.is_none() => pour,
            (Connect::Relief { spokes, angle, conductor_width, air_gap }, Connect::Relief { spokes: s, angle: a, conductor_width: w, air_gap: g }) => Connect::Relief {
                spokes: if p.entries.is_some() { spokes } else { s },
                angle: if p.angle.is_some() { angle } else { a },
                conductor_width: if p.conductor_width.is_some() { conductor_width } else { w },
                air_gap: if p.air_gap.is_some() { air_gap } else { g },
            },
            (own, _) => own,
        }
    }

    fn from_model(c: PourConnect) -> Connect {
        match c {
            PourConnect::Direct => Connect::Direct,
            PourConnect::None => Connect::None,
            PourConnect::Relief { spokes, angle, width, air_gap } => Connect::Relief { spokes, angle, conductor_width: width, air_gap },
        }
    }

    /// As stored in a pour's settings.
    pub fn to_model(self) -> PourConnect {
        match self {
            Connect::Direct => PourConnect::Direct,
            Connect::None => PourConnect::None,
            Connect::Relief { spokes, angle, conductor_width, air_gap } => PourConnect::Relief { spokes, angle, width: conductor_width, air_gap },
        }
    }
}

impl Settings {
    /// These settings with a pour's own overrides applied. [`pour`] does this itself.
    pub fn with_pour(&self, o: &PourSettings) -> Settings {
        let mut s = self.clone();
        s.clearance = o.clearance.unwrap_or(s.clearance);
        s.edge_clearance = o.edge_clearance.unwrap_or(s.edge_clearance);
        s.min_width = o.min_width.unwrap_or(s.min_width);
        s.pads = o.pads.map_or(s.pads, Connect::from_model);
        s.vias = o.vias.map_or(s.vias, Connect::from_model);
        s
    }
}

/// Grow a pad outline using the same rounded expansion as a pour's thermal gap.
pub fn offset_pad_border(outline: &[Point], offset: Coord) -> Vec<Point> {
    if outline.len() < 3 || offset <= 0 {
        return outline.to_vec();
    }
    let contour = geo::ring(outline, true);
    let mut expanded = vec![contour.clone()];
    geo::stroke_ring(&contour, offset as f64, mm(0.001) as f64, &mut expanded);
    geo::union(&expanded).into_iter().next()
        .and_then(|shape| shape.into_iter().next())
        .map_or_else(Vec::new, |ring| ring.into_iter().map(geo::point).collect())
}

/// `p` with its edges moved out by `by` and round corners, or in where `by` is negative: it can
/// then fall apart, or vanish.
pub fn grown(p: &Polygon, by: Coord) -> Vec<Polygon> {
    if by == 0 {
        return vec![p.clone()];
    }
    let rings = geo::polygon(&[std::slice::from_ref(&p.outline), &p.holes].concat());
    let mut band = vec![];
    rings.iter().for_each(|r| geo::stroke_ring(r, by.abs() as f64, mm(0.001) as f64, &mut band));
    let shapes = if by > 0 { geo::union(&[rings, band].concat()) } else { geo::op(&geo::union(&rings), &geo::union(&band), OverlayRule::Difference) };
    shapes.into_iter().map(to_polygon).collect()
}

/// The areas a ring encloses, where it may touch itself: a slit in to a hole and back becomes the hole.
pub fn unslit(ring: &[Point]) -> Vec<Polygon> {
    geo::union(&geo::polygon(&[ring.to_vec()])).into_iter().map(to_polygon).collect()
}

/// Whether two sets of polygons cover the same area, but for slivers narrower than `by`.
pub fn cover_the_same(a: &[Polygon], b: &[Polygon], by: Coord) -> bool {
    let of = |v: &[Polygon]| geo::union(&v.iter().flat_map(|p| geo::polygon(&[std::slice::from_ref(&p.outline), &p.holes].concat())).collect::<Vec<_>>());
    geo::open(&geo::op(&of(a), &of(b), OverlayRule::Xor), by as f64 / 2.0, 1.0).is_empty()
}

fn polygon_shape(p: &Polygon) -> Shapes {
    geo::union(&geo::polygon(&[std::slice::from_ref(&p.outline), &p.holes].concat()))
}

/// The area two polygons share, as polygons, without what is narrower than `by`; none when they
/// only touch or do not meet.
pub fn shared_area(a: &Polygon, b: &Polygon, by: Coord) -> Vec<Polygon> {
    geo::open(&geo::op(&polygon_shape(a), &polygon_shape(b), OverlayRule::Intersect), by as f64 / 2.0, 1.0).into_iter().map(to_polygon).collect()
}

/// Whether all of `inner` lies inside `outer`, give or take slivers narrower than `by`.
pub fn encloses(outer: &Polygon, inner: &Polygon, by: Coord) -> bool {
    geo::open(&geo::op(&polygon_shape(inner), &polygon_shape(outer), OverlayRule::Difference), by as f64 / 2.0, 1.0).is_empty()
}

/// Connection style for a target with the effective pour settings already applied.
pub fn polygon_connection(settings: &Settings, overrides: &PourSettings, rule: Option<&Rule>, what: Joins) -> Connect {
    let via = what == Joins::Via;
    let (explicit, fallback) = if via { (overrides.vias, settings.vias) } else { (overrides.pads, settings.pads) };
    if explicit.is_some() {
        return rule.filter(|r| PolygonConnect::of(r, what).over_pour == Some(true)).map_or(fallback, |r| Connect::over(r, what, fallback, settings.clearance));
    }
    // Keep the default direct via connection unless a rule explicitly scopes a via or has a style for vias.
    rule.filter(|rule| !via || !rule.queries().0.is_all() || rule.get("VIA.CONNECTSTYLE").is_some())
        .map_or(fallback, |rule| Connect::from_rule(rule, what, settings.clearance))
}

fn connection_for(book: &Book, c: &Cu, settings: &Settings, overrides: &PourSettings) -> Connect {
    if !matches!(c.role, Role::Pad | Role::Via) {
        return Connect::Direct;
    }
    let info = if book.connect.is_empty() { None } else { book.info(c) };
    let selected = info.as_ref().and_then(|info| book.connect.iter().copied().find(|rule| rule.applies(info, None)));
    let what = match c.role {
        Role::Via => Joins::Via,
        _ if info.is_some_and(|i| i.hole.is_none()) => Joins::SmdPad,
        _ => Joins::Pad,
    };
    polygon_connection(settings, overrides, selected, what)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NoPour(Id),
    NotCopper(Id),
    /// Whoever waited for it does not any more (see [`coppercraft_model::progress`]).
    Stopped,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoPour(id) => write!(f, "no pour with id {} on the board (list the board items to find it)", id.0),
            Error::NotCopper(id) => write!(f, "pour {} is not on a copper layer of the board stack (move it to a copper layer)", id.0),
            Error::Stopped => write!(f, "repouring was stopped, nothing was changed"),
        }
    }
}

impl std::error::Error for Error {}

thread_local! {
    static FILLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many fills [`pour`] has computed on this thread: lets a test prove a check never pours.
pub fn fills_poured() -> usize {
    FILLS.with(std::cell::Cell::get)
}

/// The ids of the board's pours, in pour order: a pour that lies inside another on its layer before
/// that one, else lowest `order` first, then lowest id.
pub fn pour_ids(board: &Board) -> Vec<Id> {
    order::sequence(board).into_iter().map(|i| board.items[i].id).collect()
}

/// Recompute every board pour in pour order with the board's own settings, storing each fill.
pub fn repour_all(board: &mut Board) -> Result<(), Error> {
    let s = Settings::from_board(board);
    repour_all_with(board, &s)
}

/// [`repour_all`] with explicit settings. Pours earlier in the order are obstacles to later
/// ones of other nets. On error nothing changes.
pub fn repour_all_with(board: &mut Board, s: &Settings) -> Result<(), Error> {
    let ids = pour_ids(board);
    repour_many(board, &ids, s)
}

/// Recompute the pours `ids`, in pour order, and store their fills: the same result as [`repour`]
/// on each in turn, but the board is flattened once and layers are poured side by side. On error
/// nothing changes.
pub fn repour_many(board: &mut Board, ids: &[Id], s: &Settings) -> Result<(), Error> {
    repour_on(board, ids, s, false, None).map(drop)
}

/// [`repour_many`], but a pour that is up to date when its turn comes (see [`stale`]) is left as
/// it is. Returns the pours that were refilled, in pour order.
pub fn repour_changed(board: &mut Board, ids: &[Id], s: &Settings) -> Result<Vec<Id>, Error> {
    repour_on(board, ids, s, true, None)
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// Runs `work`, which shares itself out over rayon's threads, on `n` of them. None: on all of them.
fn on_threads<T: Send>(n: Option<usize>, work: impl FnOnce() -> T + Send) -> T {
    match n.and_then(|n| rayon::ThreadPoolBuilder::new().num_threads(n).build().ok()) {
        Some(pool) => pool.install(work),
        None => work(),
    }
}

/// A pour's item index with its new fill and hash.
type Poured = (usize, Vec<Polygon>, u64);

/// One layer's work: its position, the pours to fill (item indexes, in pour order) and its copper.
type Job = (usize, Vec<usize>, Vec<Cu>);

fn repour_on(board: &mut Board, ids: &[Id], s: &Settings, changed: bool, threads: Option<usize>) -> Result<Vec<Id>, Error> {
    // A pour is only shaped by copper on its own layer, earlier pours' fills included, so each
    // layer is one job, poured in order.
    let mut layers: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let on = Copper::of(board);
    let at: HashMap<Id, usize> = board.items.iter().enumerate().filter(|(_, it)| matches!(it.kind, Kind::Pour(_))).map(|(i, it)| (it.id, i)).collect();
    for id in ids {
        let idx = *at.get(id).ok_or(Error::NoPour(*id))?;
        let layer = placed(&board.items[idx], &on)?;
        layers.entry(layer).or_default().push(idx);
    }
    if layers.is_empty() {
        return Ok(vec![]);
    }
    let mut copper: BTreeMap<usize, Vec<Cu>> = BTreeMap::new();
    for c in flat::flatten_on(board, s.tolerance.max(100), |l| layers.contains_key(&l)) {
        copper.entry(c.layer).or_default().push(c);
    }
    let book = Book::of(board);
    let jobs: Vec<Job> = layers.into_iter().map(|(layer, mut pours)| {
        pours.sort_unstable_by_key(|i| book.rank(*i));
        pours.dedup();
        (layer, pours, copper.remove(&layer).unwrap_or_default())
    }).collect();
    let watch = Watch::new(board, jobs.iter().map(|j| j.1.len()).sum());
    let was = changed.then(|| apart::before(board)).flatten();
    let was = was.as_ref().map(Before::of);
    let mut done: Vec<Poured> = on_threads(threads, || {
        jobs.into_par_iter().flat_map_iter(|job| repour_layer(&book, was.as_ref(), job, s, changed, &watch)).collect()
    });
    if watch.stopped.load(Relaxed) {
        return Err(Error::Stopped);
    }
    FILLS.with(|n| n.set(n.get() + done.len()));
    done.sort_unstable_by_key(|(idx, ..)| book.rank(*idx));
    Ok(done.into_iter().map(|(idx, fill, hash)| {
        if let Kind::Pour(p) = &mut board.items[idx].kind {
            p.fill = fill.into();
            p.poured = hash;
        }
        board.items[idx].id
    }).collect())
}

/// Tells whoever waits which pour is next and how many are done.
struct Watch {
    to: Option<coppercraft_model::progress::Sink>,
    copper: Copper,
    done: AtomicUsize,
    total: usize,
    stopped: AtomicBool,
    told: Mutex<Option<usize>>,
}

impl Watch {
    fn new(board: &Board, total: usize) -> Watch {
        Watch { to: coppercraft_model::progress::sink(), copper: Copper::of(board), done: AtomicUsize::new(0), total, stopped: AtomicBool::new(false), told: Mutex::new(None) }
    }

    /// The pour at item `idx` begins. False when the fills are not wanted any more.
    fn begin(&self, board: &Board, idx: usize) -> bool {
        let (Some(to), Kind::Pour(p)) = (&self.to, &board.items[idx].kind) else { return true };
        let name = p.net.and_then(|n| board.net_name(n)).unwrap_or(&p.name);
        let step = format!("Pouring {name} on {}", self.copper.name(p.layer, false).unwrap_or_default());
        let mut told = self.told.lock().unwrap_or_else(|e| e.into_inner());
        if self.stopped.load(Relaxed) {
            return false;
        }
        let count = self.done.load(Relaxed);
        if told.is_some_and(|last| count <= last) {
            return true;
        }
        *told = Some(count);
        let go = to(&step, count, self.total);
        if !go {
            self.stopped.store(true, Relaxed);
        }
        go
    }
}

/// Pour the pours `pours` (item indexes, in pour order) of one layer. `cu` is the copper on that
/// layer; each new fill replaces the old one in it, where [`flat::flatten`] would put it. With
/// `changed`, pours whose hash still matches are left out.
fn repour_layer(book: &Book, was: Option<&Before>, (layer, pours, mut cu): Job, s: &Settings, changed: bool, watch: &Watch) -> Vec<Poured> {
    let board = book.board;
    let mut filled: Vec<(usize, Vec<Polygon>)> = vec![];
    if !changed {
        // An old fill can lie where the pour's outline was before, near others that do not wait for it.
        let mut old = vec![false; board.items.len()];
        pours.iter().for_each(|i| old[*i] = true);
        cu.retain(|c| c.item.is_none_or(|i| !old[i]));
    }
    for wave in waves(book, &pours, s, changed) {
        let done: Vec<(usize, Vec<Polygon>)> = wave.into_par_iter().filter(|i| watch.begin(board, *i)).filter_map(|idx| {
            watch.done.fetch_add(1, Relaxed);
            if changed && let Kind::Pour(p) = &board.items[idx].kind {
                let by_layer = Layered::of(&cu, &book.copper);
                if stamp_in(book, idx, &p.fill, s, &by_layer) == Some(p.poured) || was.is_some_and(|w| w.holds(book, idx, p.order, s, &by_layer)) {
                    return None;
                }
            }
            Some((idx, fill_of(book, idx, layer, s, &cu)))
        }).collect();
        for (idx, fill) in &done {
            let at = cu.partition_point(|c| c.item.is_some_and(|i| i < *idx));
            let end = at + cu[at..].iter().take_while(|c| c.item == Some(*idx)).count();
            cu.splice(at..end, flat::fill(&board.items[*idx], *idx, layer, fill));
        }
        filled.extend(done);
    }
    // A stamp leaves out the pour's own fill and those of later pours, so it comes out the same now.
    filled.into_par_iter().map(|(idx, fill)| {
        let hash = stamp(book, idx, &fill, s, &cu).unwrap_or(0);
        (idx, fill, hash)
    }).collect()
}

/// The pours `pours` of one layer, in pour order, in groups that can be filled side by side: each
/// pour comes after all earlier ones whose fill, which stays in their outline, may shape its own.
/// With `one_by_one` each is a group, as whether it is up to date may hang on fills further off.
fn waves(book: &Book, pours: &[usize], s: &Settings, one_by_one: bool) -> Vec<Vec<usize>> {
    let mut waves: Vec<Vec<usize>> = vec![];
    let mut before: Vec<(flat::Geo, usize)> = vec![];
    for idx in pours {
        let Kind::Pour(p) = &book.board.items[*idx].kind else { continue };
        let near = Near::new(&p.outline, &s.with_pour(&p.settings), book.gaps(*idx, s).reach(), &book.connect);
        let wave = if one_by_one { waves.len() } else { before.iter().filter(|(b, _)| near.holds(b)).map(|(_, w)| w + 1).max().unwrap_or(0) };
        if wave == waves.len() {
            waves.push(vec![]);
        }
        waves[wave].push(*idx);
        before.push((flat::Geo::Poly(vec![p.outline.clone()]), wave));
    }
    waves
}

/// Pour `id`'s item index and copper layer position.
fn find(board: &Board, id: Id) -> Result<(usize, usize), Error> {
    let idx = board.items.iter().position(|it| it.id == id).ok_or(Error::NoPour(id))?;
    Ok((idx, placed(&board.items[idx], &Copper::of(board))?))
}

/// The position of the copper layer that pour `item` is on.
fn placed(item: &Item, layers: &Copper) -> Result<usize, Error> {
    let Kind::Pour(p) = &item.kind else { return Err(Error::NoPour(item.id)) };
    match p.layer {
        Layer::Copper(_) | Layer::Plane(_) => layers.pos(p.layer).ok_or(Error::NotCopper(item.id)),
        _ => Err(Error::NotCopper(item.id)),
    }
}

/// Board pours that are out of date: what they were poured from (their outline and rules, the
/// board edge, the copper near them) or their fill changed since coppercraft-pour last poured them, or
/// coppercraft-pour never did. Compares the hash stored on each pour with a fresh one, without pouring.
/// An empty pour whose outline encloses nothing is never out of date: no repour can fill it.
pub fn stale(board: &Board) -> Vec<Id> {
    stale_of(board, &|_| true)
}

/// [`stale`] and [`pour_ids`] from one look at the board: the status bar counts the pours out of
/// date and Properties shows their place in the order from the same background check.
pub fn stale_and_order(board: &Board) -> (Vec<Id>, Vec<Id>) {
    if !board.items.iter().any(|i| matches!(i.kind, Kind::Pour(_))) {
        return (vec![], vec![]);
    }
    let s = Settings::from_board(board);
    let cu = flat::flatten(board, s.tolerance.max(100));
    let book = Book::of(board);
    let stale: Vec<Id> = stale_stamps_in(&book, &s, &cu, &|_| true).into_iter().map(|(i, _)| board.items[i].id).collect();
    (stale, book.ordered_ids())
}

/// [`stale`], of only the pours that `count`.
pub fn stale_of(board: &Board, count: &dyn Fn(Id) -> bool) -> Vec<Id> {
    if !board.items.iter().any(|i| matches!(i.kind, Kind::Pour(_)) && count(i.id)) {
        return vec![];
    }
    let s = Settings::from_board(board);
    stale_among(board, &s, &flat::flatten(board, s.tolerance.max(100)), count)
}

/// Keep the pours on `layers` that were up to date on `before` up to date on `after`, whose copper
/// is the same but lies in other pieces, such as two tracks that became one.
pub fn same_copper(before: &Board, after: &mut Board, layers: &[Layer]) {
    let pos = |l: Layer| coppercraft_model::copper::position(&coppercraft_model::copper::layers(before), l);
    let on: BTreeSet<Option<usize>> = layers.iter().map(|l| pos(*l)).collect();
    let mut ids: BTreeSet<Id> = before.items.iter().filter(|i| matches!(&i.kind, Kind::Pour(p) if p.poured != 0 && on.contains(&pos(p.layer)))).map(|i| i.id).collect();
    if ids.is_empty() {
        return;
    }
    for id in stale_of(before, &|id| ids.contains(&id)) {
        ids.remove(&id);
    }
    let s = Settings::from_board(after);
    let pours: Vec<usize> = (0..after.items.len()).filter(|i| ids.contains(&after.items[*i].id)).collect();
    let (book, cu) = (Book::of(after), flat::flatten(after, s.tolerance.max(100)));
    let now = stamps(&book, &pours, &s, &Layered::of(&cu, &book.copper));
    for (i, h) in now {
        if let Kind::Pour(p) = &mut after.items[i].kind {
            p.poured = h;
        }
    }
}

/// The [`stale`] pours of `board` that what changed since `was` has a part in: not those that were
/// out of date before and are poured from the same things now. Their fills are to be as in `was`.
pub fn stale_since(board: &Board, was: &Board) -> Vec<Id> {
    let s = Settings::from_board(board);
    let mut now = stale_stamps(board, &s, &flat::flatten(board, s.tolerance.max(100)), &|_| true);
    // Looking at the board before takes as long again, so only for these.
    if !now.is_empty() {
        let s = Settings::from_board(was);
        let pours: Vec<usize> = (0..was.items.len()).filter(|i| now.iter().any(|n| n.0 == was.items[*i].id)).collect();
        let (book, cu) = (Book::of(was), flat::flatten(was, s.tolerance.max(100)));
        let before: BTreeMap<Id, u64> = stamps(&book, &pours, &s, &Layered::of(&cu, &book.copper)).into_iter().map(|(i, h)| (was.items[i].id, h)).collect();
        now.retain(|(id, hash)| before.get(id) != Some(hash));
    }
    now.into_iter().map(|n| n.0).collect()
}

/// [`stale`], with the board's copper `cu` flattened already.
fn stale_among(board: &Board, s: &Settings, cu: &[Cu], count: &dyn Fn(Id) -> bool) -> Vec<Id> {
    stale_stamps(board, s, cu, count).into_iter().map(|n| n.0).collect()
}

/// [`stale_among`], each with the hash of what it would be poured from now.
fn stale_stamps(board: &Board, s: &Settings, cu: &[Cu], count: &dyn Fn(Id) -> bool) -> Vec<(Id, u64)> {
    let book = Book::of(board);
    stale_stamps_in(&book, s, cu, count).into_iter().map(|(i, h)| (book.board.items[i].id, h)).collect()
}

/// [`stale_stamps`] using the `book` already made for the board, giving each pour's item index.
fn stale_stamps_in(book: &Book, s: &Settings, cu: &[Cu], count: &dyn Fn(Id) -> bool) -> Vec<(usize, u64)> {
    let board = book.board;
    let pours: Vec<usize> = (0..board.items.len()).filter(|i| count(board.items[*i].id) && matches!(&board.items[*i].kind, Kind::Pour(p) if !(p.fill.is_empty() && on_one_line(&p.outline)))).collect();
    let cu = Layered::of(cu, &book.copper);
    let mut old: Vec<(usize, u64)> = stamps(book, &pours, s, &cu).into_iter().filter(|(i, h)| matches!(&board.items[*i].kind, Kind::Pour(p) if p.poured != *h)).collect();
    if !old.is_empty() && let Some(was) = apart::before(board) {
        let was = Before::of(&was);
        old.retain(|(i, _)| !matches!(&board.items[*i].kind, Kind::Pour(p) if was.holds(book, *i, p.order, s, &cu)));
    }
    old
}

/// The [`stamp`] of each pour at the item indexes `pours` with its fill as it is, in item order.
/// Each plane pour hashes all its layer's copper, seconds on a large board, so threads share them.
fn stamps(book: &Book, pours: &[usize], s: &Settings, by_layer: &Layered) -> Vec<(usize, u64)> {
    let one = |i: usize| match &book.board.items[i].kind {
        Kind::Pour(p) => Some((i, stamp_in(book, i, &p.fill, s, by_layer)?)),
        _ => None,
    };
    let n = if by_layer.cu.len() < 10_000 { 1 } else { threads().clamp(1, pours.len().max(1)) };
    let mut all: Vec<(usize, u64)> = if n == 1 {
        pours.iter().copied().filter_map(one).collect()
    } else {
        std::thread::scope(|scope| {
            let running: Vec<_> = (0..n).map(|k| scope.spawn(move || pours.iter().copied().skip(k).step_by(n).filter_map(one).collect::<Vec<_>>())).collect();
            running.into_iter().flat_map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
        })
    };
    all.sort_unstable();
    all
}

/// ` (layer, net)` to tell pour `item` from another pour of the same name on `board`, or empty when
/// its name is unique (or it has none).
pub fn same_name_extra(board: &Board, item: &Item, p: &coppercraft_model::pcb::Pour) -> String {
    if p.name.is_empty() {
        return String::new();
    }
    let duplicate = board.items.iter().chain(&board.shelved).any(|o| o.id != item.id && matches!(&o.kind, Kind::Pour(q) if q.name == p.name));
    if !duplicate {
        return String::new();
    }
    let layer = p.layer.title(board.stack.copper_count().max(2));
    let net = p.net.or(item.net).and_then(|n| board.net_name(n)).unwrap_or("no net");
    format!(" ({layer}, {net})")
}

/// Why fab files of board `bi` would have the wrong copper, with the fix: a pour of the board, or
/// of a board its panel arrays embed, is [`stale`]. None when every pour is current.
pub fn out_of_date(project: &Project, bi: usize) -> Option<String> {
    let mut boards = vec![bi];
    for a in &project.boards.get(bi)?.arrays {
        if let Ok((i, _)) = coppercraft_model::panel::child(project, a)
            && !boards.contains(&i)
        {
            boards.push(i);
        }
    }
    let (mut found, mut fix) = (vec![], vec![]);
    for i in boards {
        let Some(board) = project.boards.get(i) else { continue };
        let old = stale(board);
        let names: Vec<String> = old.iter().filter_map(|id| board.items.iter().find(|it| it.id == *id)).filter_map(|it| match &it.kind {
            Kind::Pour(p) if p.name.is_empty() => Some(it.id.0.to_string()),
            Kind::Pour(p) => Some(format!("{:?}{}", p.name, same_name_extra(board, it, p))),
            _ => None,
        }).collect();
        if !names.is_empty() {
            found.push(format!("{} on board {:?}", names.join(", "), board.name));
            let ids: Vec<String> = old.iter().map(|id| id.0.to_string()).collect();
            fix.push(format!("pcb.pour.repour {{\"board\": {i}, \"ids\": [{}]}}", ids.join(", ")));
        }
    }
    (!found.is_empty()).then(|| format!("out-of-date pour {}, so the files would have the wrong copper: repour those with {} (or Tools > Polygon Pours > Repour Modified)", found.join("; pour "), fix.join(" and ")))
}

/// Recompute one pour and store its fill, with the hash [`stale`] checks it against.
pub fn repour(board: &mut Board, id: Id, s: &Settings) -> Result<(), Error> {
    repour_many(board, &[id], s)
}

/// Take the stored fills of pours `ids` as current: store the hash [`stale`] checks against, so
/// they go stale only when what they were poured from changes. For fills made elsewhere (an
/// Altium import) or copied with their board (a panel copy).
pub fn restamp(board: &mut Board, ids: &[Id]) {
    let s = Settings::from_board(board);
    let cu = flat::flatten(board, s.tolerance.max(100));
    let book = Book::of(board);
    let pours: Vec<usize> = (0..board.items.len()).filter(|i| ids.contains(&board.items[*i].id)).collect();
    let hs = stamps(&book, &pours, &s, &Layered::of(&cu, &book.copper));
    for (i, h) in hs {
        if let Kind::Pour(p) = &mut board.items[i].kind {
            p.poured = h;
        }
    }
}

/// [`restamp`] every pour with a fill but no hash: a fill that came with the design (an import)
/// is current until something changes. Pours with no fill stay unpoured, so DRC reports them and
/// exports refuse: the polygon may never have been poured, or filling a plane failed.
pub fn adopt(board: &mut Board) {
    let ids: Vec<Id> = board.items.iter().filter(|it| matches!(&it.kind, Kind::Pour(p) if p.poured == 0 && !p.fill.is_empty())).map(|it| it.id).collect();
    if !ids.is_empty() {
        restamp(board, &ids);
    }
}

/// A quick hash for tables that are only looked things up in. It never leaves the program.
#[derive(Default)]
struct Quick(u64);

impl std::hash::Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|b| self.write_u64(u64::from(*b)));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(23) ^ n).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    fn write_i64(&mut self, n: i64) {
        self.write_u64(n as u64);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
    fn write_isize(&mut self, n: isize) {
        self.write_u64(n as u64);
    }
}

/// A table for keys that the program makes itself.
type Table<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<Quick>>;

/// FNV-1a: stable across runs and builds, so a saved hash still means the same thing.
struct Fnv(u64);

/// FNV's prime by how often it is multiplied in: a zero byte does only that.
const PRIMES: [u64; 9] = {
    let mut p = [1u64; 9];
    let mut i = 1;
    while i < 9 {
        p[i] = p[i - 1].wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    p
};

impl std::hash::Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(PRIMES[1]);
        }
    }
    /// The same as its bytes, lowest first. The high ones of most numbers are zero.
    fn write_u64(&mut self, mut n: u64) {
        let mut left = 8;
        while n != 0 {
            self.0 = (self.0 ^ (n & 0xff)).wrapping_mul(PRIMES[1]);
            n >>= 8;
            left -= 1;
        }
        self.0 = self.0.wrapping_mul(PRIMES[left]);
    }
    fn write_i64(&mut self, n: i64) {
        self.write_u64(n as u64);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
}

/// Which copper can shape a pour: what reaches near its outline's box.
struct Near {
    lo: Point,
    hi: Point,
    reach: Coord,
}

impl Near {
    /// `s` has the pour's own settings applied, `gap` is the largest it keeps, and `rules` are the
    /// board's polygon connect rules.
    fn new(outline: &[Point], s: &Settings, gap: Coord, rules: &[&Rule]) -> Near {
        // Copper further out than this cannot reach the outline: a clearance, or a spoke.
        let relief = |c: Connect| match c {
            Connect::Relief { conductor_width, air_gap, .. } => conductor_width + air_gap,
            _ => 0,
        };
        let reach = rules.iter().flat_map(|rule| [Joins::Pad, Joins::SmdPad, Joins::Via].map(|what| relief(Connect::from_rule(rule, what, s.clearance))))
            .fold(gap.max(s.clearance).max(relief(s.pads)).max(relief(s.vias)), Coord::max)
            .saturating_add(2 * s.tolerance.max(100) + 1000);
        let (mut lo, mut hi) = (Point { x: Coord::MAX, y: Coord::MAX }, Point { x: Coord::MIN, y: Coord::MIN });
        for q in outline {
            (lo.x, lo.y, hi.x, hi.y) = (lo.x.min(q.x), lo.y.min(q.y), hi.x.max(q.x), hi.y.max(q.y));
        }
        Near { lo, hi, reach }
    }

    fn holds(&self, geo: &flat::Geo) -> bool {
        self.holds_box(geo.bounds())
    }

    fn holds_box(&self, (a, b): (Point, Point)) -> bool {
        !(b.x + self.reach < self.lo.x || a.x - self.reach > self.hi.x || b.y + self.reach < self.lo.y || a.y - self.reach > self.hi.y)
    }
}

/// Copper with its box.
type Boxed<'c> = (&'c Cu, (Point, Point));

/// The flattened board by copper layer, each piece with its box: a stamp looks only at its own
/// layer, and works a box out once for all the pours of a layer.
struct Layered<'c> {
    cu: &'c [Cu],
    on: Vec<OnceLock<Vec<Boxed<'c>>>>,
}

impl<'c> Layered<'c> {
    fn of(cu: &'c [Cu], layers: &Copper) -> Layered<'c> {
        Layered { cu, on: (0..layers.count()).map(|_| OnceLock::new()).collect() }
    }

    /// The copper of `layer`, in the order of the flattened board.
    fn layer(&self, layer: usize) -> &[Boxed<'c>] {
        self.on[layer].get_or_init(|| self.cu.iter().filter(|c| c.layer == layer).map(|c| (c, c.geo.bounds())).collect())
    }
}

/// The part of a pour's `fill` outside the box of its `outline`: copper from before the outline
/// was changed elsewhere, such as a polygon reshaped in Altium and not repoured.
struct Stray {
    fill: geo::Pieces,
    bounds: geo::Bounds,
}

impl Stray {
    /// None for a fill inside the box, as every fill poured here is.
    fn of(outline: &[Point], fill: &[Polygon]) -> Option<Stray> {
        let around = |pts: &mut dyn Iterator<Item = &Point>| geo::bounds(&pts.map(|p| geo::ip(*p)).collect::<Vec<_>>());
        let own = around(&mut outline.iter());
        let bounds = around(&mut fill.iter().flat_map(|f| &f.outline));
        if fill.is_empty() || own.has(bounds.lo) && own.has(bounds.hi) {
            return None;
        }
        let rings = |f: &Polygon| geo::polygon(&std::iter::once(f.outline.clone()).chain(f.holes.iter().cloned()).collect::<Vec<_>>());
        Some(Stray { fill: geo::Pieces::new(fill.iter().flat_map(rings).collect()), bounds })
    }

    /// Whether `c`, which must keep `gap` from the fill, comes nearer. Copper at the gap itself
    /// does not, give or take the tolerance, so a pour that suits its board stays current.
    fn meets(&self, c: &Cu, gap: Coord, tol: Coord) -> bool {
        let (lo, hi) = c.geo.bounds();
        if !self.bounds.grow(gap).meets(&geo::bounds(&[geo::ip(lo), geo::ip(hi)])) {
            return false;
        }
        let mut grown = vec![];
        c.geo.grown((gap - 2 * tol - 1000).max(0) as f64, tol as f64, &mut grown);
        geo::union(&grown).iter().any(|sh| self.fill.overlap(sh))
    }
}

/// The hash of everything the fill of the pour at item index `idx` is poured from, and of its
/// `fill`: the pour itself, its settings over `s`, the board edge and cutouts, and the
/// copper on its layer (earlier pours' fills included) that reaches near its outline, or runs into
/// a fill left outside that ([`Stray`]), and on a
/// plane its rules and the outlines and nets of the pours that split it. `cu` is
/// the flattened board. None for a pour not on a copper layer. Never 0.
fn stamp(book: &Book, idx: usize, fill: &[Polygon], s: &Settings, cu: &[Cu]) -> Option<u64> {
    stamp_in(book, idx, fill, s, &Layered::of(cu, &book.copper))
}

/// [`stamp`] on copper already sorted by layer.
fn stamp_in(book: &Book, idx: usize, fill: &[Polygon], s: &Settings, cu: &Layered) -> Option<u64> {
    let Kind::Pour(p) = &book.board.items[idx].kind else { return None };
    stamp_as(book, idx, p.order, fill, s, cu)
}

/// [`stamp`] as if the pour's order number were `order`, with the same pours above it.
fn stamp_as(book: &Book, idx: usize, order: u32, fill: &[Polygon], s: &Settings, cu: &Layered) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let (board, layers) = (book.board, &book.copper);
    let item = &board.items[idx];
    let Kind::Pour(p) = &item.kind else { return None };
    let gaps = book.gaps(idx, s);
    let mut s = s.with_pour(&p.settings);
    s.edge_clearance = book.edge_clearance(idx, &s);
    let layer = match p.layer {
        Layer::Copper(_) | Layer::Plane(_) => layers.pos(p.layer)?,
        _ => return None,
    };
    let tol = s.tolerance.max(100);
    let mut h = Fnv(0xcbf2_9ce4_8422_2325);
    format!("{:?}|{:?}|{}|{:?}|{}|{:?}", p.layer, p.net.or(item.net), order, p.outline, p.remove_islands, s).hash(&mut h);
    for f in fill {
        f.outline.hash(&mut h);
        f.holes.hash(&mut h);
    }
    let edges = book.edges(tol);
    for l in edges.outline.iter().chain(&edges.cutouts) {
        l.hash(&mut h);
    }
    // Only where they are set and count, so the pours that have neither stay up to date.
    if let Some(a) = p.settings.min_island.filter(|_| !matches!(layers.0[layer], Layer::Plane(_))) {
        ("smallest island", a).hash(&mut h);
    }
    if all_dead(p, p.net.or(item.net)) {
        "all dead".hash(&mut h);
    }
    // Only gaps a scoped rule or the pour itself changes count, so other boards' pours stay current.
    let odd = |gap: Coord, h: &mut Fnv| if gap != s.clearance { gap.hash(h) };
    // A plane fills from its own rules, hole by hole, and the other pours on it split it: their
    // outlines and nets decide its holes' joins.
    let plane = matches!(layers.0[layer], Layer::Plane(_));
    if plane {
        for kind in [RuleKind::PlaneClearance, RuleKind::PlaneConnect] {
            format!("{:?}", of_kind(&board.rules, &kind)).hash(&mut h);
        }
        // A plane saved before the values for pads and vias apart were read has the wrong joins.
        if of_kind(&board.rules, &RuleKind::PlaneConnect).into_iter().any(plane::misread) {
            "pads and vias apart".hash(&mut h);
        }
        for it in &board.items {
            if let Kind::Pour(q) = &it.kind && layers.pos(q.layer) == Some(layer) {
                q.outline.hash(&mut h);
                q.net.or(it.net).hash(&mut h);
            }
        }
        // Marks a fill that leaves its smaller splits free; one saved before it did is out of date.
        let splits = plane::splits(board, layers, layer);
        let on = plane::On { net: p.net.or(item.net), splits: &splits, idx };
        for split in plane::taken(&splits, idx, on.net) {
            split.2.hash(&mut h);
            odd(gaps.to_pour(split.3), &mut h);
        }
        // A scoped rule reaches a hole through its net class or part, which the rule's text does
        // not show. Only the holes it changes count, so other boards' planes stay up to date.
        let rules = plane::Rules::of(book);
        for &(c, _) in cu.layer(layer).iter().filter(|(c, _)| rules.scoped() && matches!(c.role, Role::Hole(_))) {
            if let Some(how) = rules.special(c, &on, &s, &p.settings) {
                format!("{:?}{how:?}", c.at).hash(&mut h);
            }
        }
    }
    let near = Near::new(&p.outline, &s, gaps.reach(), &book.connect);
    let stray = Stray::of(&p.outline, fill).filter(|_| !plane);
    let later = |i: usize| book.rank(i).is_some_and(|r| Some(r) >= book.rank(idx));
    for &(c, at) in cu.layer(layer).iter().filter(|(c, _)| c.item.is_none_or(|i| !later(i))) {
        // A plane's antipads and reliefs come from its own rules, so all its layer's copper counts.
        let same = c.net.is_some() && c.net == p.net.or(item.net);
        if !plane && !near.holds_box(at) && (same || !stray.as_ref().is_some_and(|x| x.meets(c, gaps.to(c), tol))) {
            continue;
        }
        c.hash_into(&mut h);
        let mut apart = !same;
        if same && matches!(c.role, Role::Pad | Role::Via) {
            let connection = connection_for(book, c, &s, &p.settings);
            let baseline = if c.role == Role::Pad { s.pads } else { s.vias };
            if connection != baseline {
                format!("{connection:?}").hash(&mut h);
            }
            apart = connection == Connect::None;
        }
        if match c.role {
            Role::Cutout => false,
            // Holes in a plane and its keep-outs do not follow the Clearance rules.
            Role::KeepOut => !plane,
            Role::Hole(plated) => !(plane || plated && same),
            _ => apart && (!plane || c.role == Role::Copper),
        } {
            odd(gaps.to(c), &mut h);
        }
    }
    Some(h.finish().max(1))
}

/// The fill of the board pour `id`, without storing it. `s` is the board-level base; the
/// pour's own settings override it. Fills of pours earlier in the pour
/// order (other nets) are obstacles; later ones are ignored.
pub fn pour(board: &Board, id: Id, s: &Settings) -> Result<Vec<Polygon>, Error> {
    FILLS.with(|n| n.set(n.get() + 1));
    let (idx, layer) = find(board, id)?;
    Ok(fill_of(&Book::of(board), idx, layer, s, &flat::flatten(board, s.tolerance.max(100))))
}

/// The fill of the pour at item index `idx`, on copper layer `layer`, from the flattened copper
/// `cu` (at least all of that layer's).
fn fill_of(book: &Book, idx: usize, layer: usize, s: &Settings, cu: &[Cu]) -> Vec<Polygon> {
    let (board, layers) = (book.board, &book.copper);
    let item = &board.items[idx];
    let Kind::Pour(p) = &item.kind else { return vec![] };
    let gaps = book.gaps(idx, s);
    let mut s = s.with_pour(&p.settings);
    s.edge_clearance = book.edge_clearance(idx, &s);
    let s = &s;
    let net = p.net.or(item.net);
    let tol = s.tolerance.max(100);
    let tolf = tol as f64;
    // Pours later in the order, and this one, do not count as copper here.
    let later = |i: usize| book.rank(i).is_some_and(|r| Some(r) >= book.rank(idx));

    let outline: Vec<Contour> = geo::polygon(std::slice::from_ref(&p.outline));
    let mut allowed = geo::union(&outline);
    if !board.outline.is_empty() {
        allowed = geo::op(&allowed, &book.area(s.edge_clearance, tol), OverlayRule::Intersect);
    }

    if matches!(layers.0[layer], Layer::Plane(_)) {
        let splits = plane::splits(board, layers, layer);
        let here: Vec<&Cu> = cu.iter().filter(|c| c.layer == layer && c.item.is_none_or(|i| !later(i))).collect();
        let fill = plane::fill(&gaps, &here, &plane::On { net, splits: &splits, idx }, s, &p.settings, &allowed, tolf);
        return fill.into_iter().filter(|sh| geo::area(sh) > 0.0).map(to_polygon).collect();
    }
    if s.remove_islands && all_dead(p, net) {
        return vec![];
    }
    // A small pour on a big board must not pay for all the copper on its layer.
    let near = Near::new(&p.outline, s, gaps.reach(), &book.connect);
    let same = |c: &Cu| net.is_some() && c.net == net;
    let clear = |c: &Cu| gaps.to(c) as f64;
    let islands = s.remove_islands && p.remove_islands && net.is_some();
    let is_pour = |c: &Cu| c.item.is_some_and(|i| board.items.get(i).is_some_and(|it| matches!(it.kind, Kind::Pour(_))));
    let mut own: Vec<Contour> = vec![];
    let mut joined: Vec<Contour> = vec![];
    let mut cuts: Vec<(&Cu, f64)> = vec![];
    let mut reliefs: Vec<(&Cu, Connect)> = vec![];
    for c in cu.iter().filter(|c| c.layer == layer && !c.drilled && c.item.is_none_or(|i| !later(i)) && near.holds(&c.geo)) {
        let connect = if same(c) { connection_for(book, c, s, &p.settings) } else { Connect::Direct };
        match c.role {
            Role::Cutout => cuts.push((c, 0.0)),
            Role::Hole(true) if same(c) => {}
            Role::KeepOut | Role::Hole(_) => cuts.push((c, clear(c))),
            _ if !same(c) || connect == Connect::None => cuts.push((c, clear(c))),
            _ => {
                if islands {
                    c.geo.grown(0.0, tolf, if is_pour(c) { &mut joined } else { &mut own });
                }
                if let Connect::Relief { .. } = connect {
                    reliefs.push((c, connect));
                }
            }
        }
    }
    let mut obstacles = tiles::Obstacle::all(&cuts);
    tiles::thin(&mut obstacles);
    let reliefs: Vec<_> = reliefs.iter().filter_map(|(c, k)| {
        let Connect::Relief { spokes: n, angle, conductor_width, air_gap } = *k else { return None };
        Some(tiles::Relief { gap: tiles::Obstacle::new(c, air_gap as f64), bars: spoke_bars(c, angle, n, air_gap as f64, conductor_width as f64, |_| c.at) })
    }).collect();
    let mut fill = tiles::fill(&allowed, &obstacles, &reliefs, s.min_width as f64 / 2.0, tolf);

    if islands {
        let own = geo::Pieces::new(own);
        let joined = geo::Pieces::new(joined);
        fill.retain(|sh| own.overlap(sh) || joined.meets(sh));
    }
    let least = p.settings.min_island.unwrap_or(0) as f64;
    fill.into_iter().map(|sh| (geo::area(&sh), sh)).filter(|(a, _)| *a > 0.0 && *a >= least).map(|(_, sh)| to_polygon(sh)).collect()
}

/// Whether all copper of a pour on `net` is dead, and the pour asks for none.
fn all_dead(p: &coppercraft_model::pcb::Pour, net: Option<coppercraft_model::pcb::NetId>) -> bool {
    net.is_none() && p.remove_islands && p.settings.remove_dead
}

/// How far a spoke starts behind its place, in nanometres: opposite ones overlap, and do not only touch.
const OVER: f64 = 100.0;

/// The bars of a relief's `n` spokes, the first at `angle` past the copper's own, each running
/// from where `from` puts it for its direction, across the copper, `beyond` and one `width` more.
pub(crate) fn spoke_bars(c: &Cu, angle: f64, n: u8, beyond: f64, width: f64, from: impl Fn((f64, f64)) -> Point) -> Vec<Contour> {
    let mut bars = vec![];
    for i in 0..n.max(1) {
        let a = (c.angle + angle + 360.0 * f64::from(i) / f64::from(n.max(1))).to_radians();
        let d = (a.cos(), a.sin());
        let at = from(d);
        let len = c.geo.reach(at, d) + beyond + width;
        let on = |far: f64| (at.x as f64 + d.0 * far, at.y as f64 + d.1 * far);
        bars.extend(geo::bar(on(-OVER), on(len), width / 2.0 - 2.0));
    }
    bars
}

fn to_polygon(sh: Vec<Contour>) -> Polygon {
    let mut rings = sh.into_iter().map(|c| c.into_iter().map(geo::point).collect::<Vec<Point>>());
    Polygon { outline: rings.next().unwrap_or_default(), holes: rings.collect() }
}

/// The area in the board's outline loops: a loop inside another is an opening in it, and one inside
/// that is board again, such as the boards in the frame of a panel. With `whole`, a loop is only
/// inside another when every point of it is.
fn material(loops: Vec<Contour>, whole: bool) -> Shapes {
    let mut by_size: Vec<(f64, geo::Bounds, Contour)> = loops.into_iter().map(|c| (geo::area(&vec![c.clone()]), geo::bounds(&c), c)).collect();
    by_size.sort_by(|a, b| b.0.total_cmp(&a.0));
    let depth: Vec<usize> = by_size.iter().map(|(size, _, c)| {
        let around = |(of, b, o): &&(f64, geo::Bounds, Contour)| {
            size < of && c.iter().all(|p| b.has(*p)) && if whole { c.iter().all(|p| geo::inside(std::slice::from_ref(o), *p)) } else { c.iter().filter(|p| geo::inside(std::slice::from_ref(o), **p)).count() * 2 > c.len() }
        };
        by_size.iter().filter(around).count()
    }).collect();
    let level = |d: usize| geo::union(&by_size.iter().zip(&depth).filter(|(_, at)| **at == d).map(|(l, _)| l.2.clone()).collect::<Vec<_>>());
    (1..=depth.iter().copied().max().unwrap_or(0)).fold(level(0), |area, d| geo::op(&area, &level(d), if d % 2 == 1 { OverlayRule::Difference } else { OverlayRule::Union }))
}

/// The area that closed `rings` cover as clean rings: a ring inside another is a hole, and rings
/// that overlap or repeat are one area.
pub fn fill_rings(rings: &[Vec<Point>]) -> Vec<Vec<Point>> {
    let loops = rings.iter().map(|r| geo::ring(r, true)).collect();
    material(loops, true).into_iter().flatten().map(|c| c.into_iter().map(geo::point).collect()).collect()
}

/// The board less its cutouts, shrunk by the edge clearance.
fn board_area(Edges { outline, cutouts }: &Edges, edge: Coord, tol: Coord) -> Shapes {
    let tolf = tol as f64;
    let mut area = material(outline.iter().map(|l| geo::ring(l, true)).collect(), false);
    let mut band: Vec<Contour> = vec![];
    for c in cutouts {
        band.push(geo::ring(c, true));
    }
    // Flattened arcs may stray `tol` from the true edge, either way.
    let r = edge as f64 + tolf;
    for l in outline.iter().chain(cutouts) {
        let c: Contour = l.iter().map(|p| geo::ip(*p)).collect();
        geo::stroke_ring(&c, r, tolf, &mut band);
    }
    area = geo::op(&area, &geo::union(&band), OverlayRule::Difference);
    area
}

/// The board's cutouts as closed loops: its own, cutout regions and those in footprints.
fn cutouts(board: &Board, tol: Coord) -> Vec<Vec<Point>> {
    let mut cutouts: Vec<Vec<Point>> = board.cutouts.iter().flat_map(|c| loops(c, tol)).collect();
    cutouts.extend(coppercraft_shapes::cutouts(board));
    cutouts
}

#[cfg(test)]
mod tests;
