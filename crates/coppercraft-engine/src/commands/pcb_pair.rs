//! Differential pairs: steered through a list of points as a person does with the mouse
//! (`pcb.route.diff_pair`), or routed from part to part by themselves.

use super::board::{LayerArg, layer};
use super::design::board_pad;
use super::pcb_route::{blocked, blocked_message, layer_name, mm, repour_crossed, via_size};
use super::{Len, P, board_mut, parse_len};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::{Id, pcb};
use coppercraft_route::{Corner, Hop, InteractivePair, Mode, PairProposal, PairStart, SteerOptions};
use serde::Deserialize;
use serde_json::{Value, json};

mod thin;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_ROUTE_DIFF_PAIR, &PCB_ROUTE_AUTO_PAIR, &PCB_ROUTE_DIFF_PAIRS_ALL]
}

/// A stop of a steered pair: a point, its two pads, or a name: a pad, a part, `"via"`, `"flip"` or
/// a setting (see [`pair_stop`]).
#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum Stop {
    At(P),
    Pads([String; 2]),
    Name(String),
}

impl Stop {
    fn is_via(&self) -> bool {
        matches!(self, Stop::Name(n) if n == "via" || n.starts_with("via:"))
    }
}

/// A stop that changes how the pair is routed from there on: `"width:0.2mm"`, `"gap:0.15mm"`,
/// `"via_size:0.45mm/0.2mm"`, `"via_spacing:0.6mm"`, `"gather:1mm"`, `"arc_radius:1mm"` (each takes "rule"
/// to go back to the default), `"ground_vias:on"`, `"mode:shove"` or `"corner:arc45"`.
/// False when `stop` is none of these.
pub fn pair_stop(r: &mut InteractivePair, stop: &str) -> std::result::Result<bool, String> {
    let Some((what, v)) = stop.split_once(':') else { return Ok(false) };
    let len = || match v {
        "rule" => Ok(None),
        _ => parse_len(v).filter(|w| *w > 0).map(Some).ok_or_else(|| format!("`{v}` is not a length (try \"{what}:0.2mm\", or \"{what}:rule\")")),
    };
    let (width, gap) = (r.options().width, r.options().gap);
    match what {
        "width" => r.set_size(len()?, gap)?,
        "gap" => r.set_size(width, len()?)?,
        "via_size" => r.set_via(if v == "rule" { None } else { Some(via_size(v)?) }),
        "via_spacing" => r.set_via_spacing(len()?),
        "gather" => r.set_gather(len()?),
        "arc_radius" => r.set_arc_radius(len()?),
        "ground_vias" => r.set_ground_vias(match v {
            "on" => true,
            "off" => false,
            _ => return Err(format!("`{stop}` is not \"ground_vias:on\" or \"ground_vias:off\"")),
        }),
        "mode" => r.set_mode(serde_json::from_value(json!(v)).map_err(|_| format!("`{v}` is not a mode: walkaround, shove, hug_push, stop or ignore"))?),
        "corner" => r.set_corner(serde_json::from_value(json!(v)).map_err(|_| format!("`{v}` is not a corner: 45, arc45, 90, arc90 or any"))?),
        _ => return Ok(false),
    }
    Ok(true)
}

/// `"vias:3@x,y,x,y"`: the layer, then the positive and the negative via in nanometres.
fn vias_at(b: &pcb::Board, stop: &str) -> Result<(pcb::Layer, [Point; 2])> {
    let bad = || Error::Refused(format!("`{stop}` is not \"vias:LAYER@x,y,x,y\" (the positive then the negative via, in nanometres)"));
    let (to, at) = stop.strip_prefix("vias:").and_then(|s| s.split_once('@')).ok_or_else(bad)?;
    let n: Vec<i64> = at.split(',').map(|v| v.parse().map_err(|_| bad())).collect::<Result<_>>()?;
    let [x, y, u, v] = n[..] else { return Err(bad()) };
    Ok((layer(b, &LayerArg::S(to.into()))?, [pt(x, y), pt(u, v)]))
}

fn via_stop(to: pcb::Layer) -> Option<Value> {
    if let pcb::Layer::Copper(n) = to { Some(json!(format!("via:{n}"))) } else { None }
}

/// The stops that do what the pair did by itself.
fn hop_stops(h: Hop) -> Vec<Value> {
    let point = |at: Point| json!([at.x, at.y]);
    match h {
        Hop::To(at) => vec![point(at)],
        Hop::Change(at, to) => std::iter::once(point(at)).chain(via_stop(to)).collect(),
        Hop::Vias(None) => vec![json!("via_size:rule")],
        Hop::Vias(Some((d, h))) => vec![json!(format!("via_size:{}mm/{}mm", d as f64 / 1e6, h as f64 / 1e6))],
        Hop::Width(None) => vec![json!("width:rule")],
        Hop::Width(Some(w)) => vec![json!(format!("width:{}mm", w as f64 / 1e6))],
    }
}

/// A pair steered by hand, with the stops that make `pcb.route.diff_pair` lay the same pair again.
pub struct Steering {
    r: InteractivePair,
    stops: Vec<Value>,
}

impl Steering {
    pub fn new(r: InteractivePair) -> Steering {
        Steering { r, stops: vec![] }
    }
    pub fn pair(&self) -> &InteractivePair {
        &self.r
    }
    /// The `to_points` so far. They go with `partial`, as a click may fall short of the cursor.
    pub fn stops(&self) -> &[Value] {
        &self.stops
    }
    /// The pair with its head to `at`; nothing is kept.
    pub fn show(&mut self, at: Point) -> PairProposal {
        self.r.move_to(at)
    }
    /// Keep the pair as far as it gets to `at`. False when nothing was kept.
    pub fn click(&mut self, at: Point) -> bool {
        self.stops.push(json!([at.x, at.y]));
        self.r.aim(at);
        self.r.fix()
    }
    /// Go on to the pads at `at` without any more help, changing layer where the pair must. When
    /// there is no way nothing is kept.
    pub fn finish(&mut self, at: Point) -> std::result::Result<(), String> {
        let hops = self.r.find_to(at)?;
        self.stops.extend(hops.iter().flat_map(|h| hop_stops(*h)));
        Ok(())
    }
    /// Two vias where the head is, and on on `to`.
    pub fn change_layer(&mut self, to: pcb::Layer) -> std::result::Result<(), String> {
        let at = self.r.cursor();
        if let Some(at) = at {
            self.r.aim(at);
        }
        self.r.switch_to(to)?;
        self.stops.extend(at.map(|at| json!([at.x, at.y])));
        self.stops.extend(via_stop(to));
        Ok(())
    }
    /// Two vias to `to` on the pointer; see [`InteractivePair::ride`].
    pub fn ride(&mut self, to: pcb::Layer) -> std::result::Result<(), String> {
        self.r.ride(to)
    }
    /// The vias at `at` with both tracks led to them.
    pub fn ride_to(&mut self, at: Point) -> PairProposal {
        let moved = self.r.ride_to(at);
        self.r.ride_route();
        if self.r.riding().is_some_and(|r| r.2.is_none()) { self.r.proposal() } else { moved }
    }
    /// The vias at `at` and whether they have room, quick enough for every move. The tracks are
    /// led to them by [`InteractivePair::ride_route`] on a [`Self::copy`] of the pair.
    pub fn ride_look(&mut self, at: Point) -> PairProposal {
        self.r.ride_to(at)
    }
    /// A copy of the pair to work on elsewhere.
    pub fn copy(&self) -> InteractivePair {
        self.r.clone()
    }
    /// Go on from such a copy, once nothing has changed here meanwhile.
    pub fn take(&mut self, copy: InteractivePair) {
        self.r = copy;
    }
    pub fn ride_space(&mut self, wider: bool) {
        self.r.ride_space(wider);
    }
    pub fn ride_skew(&self) -> Option<i64> {
        self.r.ride_skew()
    }
    pub fn ride_use_turn(&mut self, hand: u8) {
        self.r.ride_use_turn(hand);
    }

    pub fn ride_turn(&mut self) {
        self.r.ride_turn();
    }
    pub fn ride_off(&mut self) {
        self.r.ride_off();
    }
    /// A click on the riding vias: placed exactly as shown. False where there is no room.
    pub fn ride_place(&mut self) -> bool {
        let Some((to, ..)) = self.r.riding() else { return false };
        let Some([a, b]) = self.r.ride_place() else { return false };
        if let pcb::Layer::Copper(n) = to {
            self.stops.push(json!(format!("vias:{n}@{},{},{},{}", a.x, a.y, b.x, b.y)));
        }
        true
    }
    /// Change a setting from here on (see [`pair_stop`]).
    pub fn set(&mut self, stop: &str) -> std::result::Result<(), String> {
        // Vias on the pointer come off for the change, and back on at their new size.
        let to = self.r.riding().map(|r| r.0);
        self.r.ride_off();
        let set = pair_stop(&mut self.r, stop);
        if matches!(set, Ok(true)) {
            self.stops.push(json!(stop));
        }
        if let Some(to) = to {
            self.r.ride(to)?;
        }
        if set? { Ok(()) } else { Err(format!("`{stop}` is not a setting of a pair")) }
    }
    pub fn flip(&mut self) {
        self.r.flip_corner();
        self.stops.push(json!("flip"));
    }
    /// Take the last click or layer change back; a setting changed since stays. False when there is none.
    pub fn back(&mut self) -> bool {
        let back = self.r.back();
        if back {
            self.stops.push(json!("back"));
        }
        back
    }
}

#[derive(Deserialize)]
struct Steer {
    #[serde(default)]
    board: usize,
    from: Stop,
    to_points: Vec<Stop>,
    pair: Option<String>,
    layer: Option<LayerArg>,
    mode: Option<Mode>,
    corner: Option<Corner>,
    width: Option<Len>,
    gap: Option<Len>,
    via_size: Option<String>,
    via_spacing: Option<Len>,
    gather: Option<Len>,
    arc_radius: Option<Len>,
    #[serde(default)]
    ground_vias: bool,
    #[serde(default)]
    partial: bool,
    #[serde(default)]
    straight_on: bool,
}

impl Steer {
    /// The widths the caller asked for, by `width` or a `"width:"` stop.
    fn asked_widths(&self) -> Vec<i64> {
        let mut widths: Vec<i64> = self.width.map(|w| w.0).into_iter().collect();
        for t in &self.to_points {
            if let Stop::Name(n) = t
                && let Some(v) = n.strip_prefix("width:").and_then(parse_len).filter(|w| *w > 0)
            {
                widths.push(v);
            }
        }
        widths
    }
}

/// Where a pair starts: a point, a pad or two, or the pads of the pair on a part.
fn start_of(b: &pcb::Board, a: &Steer) -> Result<PairStart> {
    Ok(match &a.from {
        Stop::At(p) => PairStart::At(p.pt()),
        Stop::Pads([p, n]) => PairStart::Pads(coppercraft_route::PairEnd { pos: p.clone(), neg: n.clone() }),
        Stop::Name(n) if n.contains('.') => PairStart::At(board_pad(b, n)?.0),
        Stop::Name(des) => {
            let to = a.to_points.iter().rev().find_map(|t| if let Stop::Name(n) = t { b.components.iter().find(|c| c.designator == *n) } else { None });
            let to = to.map_or_else(|| des.clone(), |c| c.designator.clone());
            let pair = pick_pair(b, a.pair.as_deref(), None, &PairAt::Part(des.clone()), &PairAt::Part(to))?;
            PairStart::Pads(coppercraft_route::pair_end(b, &pair, des).map_err(Error::Refused)?)
        }
    })
}

/// The pad at the end of the way: of this pair, and on this layer.
fn end_pad(b: &pcb::Board, r: &InteractivePair, name: &str) -> Result<Point> {
    let pad = if name.contains('.') { name.to_string() } else { coppercraft_route::pair_end(b, r.pair(), name).map_err(Error::Refused)?.pos };
    let (at, on, net) = board_pad(b, &pad)?;
    if net != Some(r.pair().pos) && net != Some(r.pair().neg) {
        return Err(Error::Refused(format!("{pad} is on {}, not on a net of pair {}", net.and_then(|n| b.net_name(n)).unwrap_or("no net"), r.pair().name)));
    }
    if on != pcb::Layer::MultiLayer && on != r.layer() {
        return Err(Error::Refused(format!("{pad} is on {} and the pair on {}: add a \"via\" stop first (\"via:bottom\" names the layer)", layer_name(b, on), layer_name(b, r.layer()))));
    }
    Ok(at)
}

/// The two pads at the end of the way: one for each track, and next to each other.
fn end_pads(b: &pcb::Board, r: &InteractivePair, pads: &[String; 2]) -> Result<Point> {
    let [p, q] = pads;
    let (at, other) = (end_pad(b, r, p)?, end_pad(b, r, q)?);
    let name = |net: pcb::NetId| b.net_name(net).unwrap_or("?").to_string();
    let (net, second) = (board_pad(b, p)?.2, board_pad(b, q)?.2);
    if net == second {
        return Err(Error::Refused(format!("{p} and {q} are both on {}: give one pad on {} and one on {}", net.map(name).unwrap_or_default(), name(r.pair().pos), name(r.pair().neg))));
    }
    let want = if net == Some(r.pair().pos) { [at, other] } else { [other, at] };
    if r.lands_at(at) != Some(want) {
        return Err(Error::Refused(format!("pair {} cannot finish on {p} and {q} together: another pad of the pair is nearer to {p}. Name {p} alone to finish on it and that one", r.pair().name)));
    }
    Ok(at)
}

/// A pad to finish on for a pair that finds its own way: on any layer, and of a part that has only
/// one of the two nets (a capacitor in each line) the pad of that one.
fn any_pad(b: &pcb::Board, r: &InteractivePair, name: &str) -> Result<Point> {
    let nets = [r.pair().pos, r.pair().neg];
    let pads: Vec<String> = match b.components.iter().find(|c| c.designator == name) {
        Some(c) => c.footprint.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) if p.net.or(i.net).is_some_and(|n| nets.contains(&n)) => Some(format!("{name}.{}", p.name)),
            _ => None,
        }).collect(),
        None => vec![name.to_string()],
    };
    let none = || Error::Refused(format!("{name} has no pad on a net of pair {}", r.pair().name));
    let (at, _, net) = board_pad(b, pads.first().ok_or_else(none)?)?;
    if net.is_some_and(|n| nets.contains(&n)) { Ok(at) } else { Err(none()) }
}

/// `"auto"`: the pair finds its own way to the stop after it, on whatever layers it takes. Returns
/// the stops that lead there.
fn auto(b: &pcb::Board, r: &mut InteractivePair, to: Option<&Stop>) -> Result<Vec<Value>> {
    let (what, at) = match to {
        Some(Stop::At(p)) => (mm(p.pt()), p.pt()),
        Some(Stop::Pads([p, _])) => (p.clone(), any_pad(b, r, p)?),
        Some(Stop::Name(n)) => (n.clone(), any_pad(b, r, n)?),
        None => return Err(Error::Refused("\"auto\" needs the pad or part to finish on as the stop after it".into())),
    };
    let hops = r.find_to(at).map_err(|e| Error::Refused(format!("pair {} found no way to {what} by itself: {e}. Put points and \"via\" stops before \"auto\" to take it past that place, allow smaller sizes there (\"width:0.1mm\", \"via_size:0.45mm/0.2mm\"), or move what is in the way", r.pair().name)))?;
    Ok(hops.into_iter().flat_map(hop_stops).collect())
}

/// What came of the stops: what was in the way of the first that was not reached, and the stops
/// the pair found by itself.
#[derive(Default)]
struct Went {
    stuck: Option<Vec<String>>,
    found: Vec<Value>,
}

/// Why a pair that found no room could not finish: at the end pads P and N are the other way
/// round from where it starts, seen along the way from one to the other.
fn crossed(b: &pcb::Board, pair: &coppercraft_route::Pair, starts: [Point; 2], ends: Option<[Point; 2]>) -> Option<String> {
    let ends = ends?;
    let mid = |[p, q]: [Point; 2]| ((p.x + q.x) as f64 / 2.0, (p.y + q.y) as f64 / 2.0);
    let ((x0, y0), (x1, y1)) = (mid(starts), mid(ends));
    // The sine of the angle between the way there and the line from P to N: which side P is on.
    let side = |[p, n]: [Point; 2]| {
        let (dx, dy, px, py) = (x1 - x0, y1 - y0, (p.x - n.x) as f64, (p.y - n.y) as f64);
        (dx * py - dy * px) / (dx.hypot(dy) * px.hypot(py))
    };
    // Pads nearly in line with the way there are on neither side.
    let (from, to) = (side(starts), side(ends));
    if !(from * to < 0.0 && from.abs() > 0.5 && to.abs() > 0.5) {
        return None;
    }
    let pad = |at: Point, net: pcb::NetId| {
        let part = b.components.iter().find_map(|c| c.footprint.items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Pad(p) if p.net.or(i.net) == Some(net) && c.placement.apply(p.at) == at => Some(coppercraft_drc::names::pad_name(&c.designator, &p.name)),
            _ => None,
        }));
        format!("{} ({})", part.unwrap_or_else(|| format!("the pad at {}", mm(at))), b.net_name(net).unwrap_or("?"))
    };
    Some(format!("at {} and {}, P and N are the other way round from where the pair starts, and there is no room to turn it over. Swap P and N at one end (in the schematic, if the part allows it), or leave room for the pair to loop round, on another layer if this one is full", pad(ends[0], pair.pos), pad(ends[1], pair.neg)))
}

/// Take the pair through the stops. With `partial` a stop it cannot reach is left where it got to
/// and the next one tried from there; what was in the way of the first such stop is returned.
fn through(b: &pcb::Board, r: &mut InteractivePair, a: &Steer) -> Result<Went> {
    let mut went = Went::default();
    let mut stops = a.to_points.iter().enumerate();
    while let Some((i, t)) = stops.next() {
        let (what, at) = match t {
            Stop::At(p) => (mm(p.pt()), p.pt()),
            Stop::Pads(pads) => (pads.join(" and "), end_pads(b, r, pads)?),
            Stop::Name(n) if n == "flip" => {
                r.flip_corner();
                continue;
            }
            Stop::Name(n) if n == "auto" => {
                match auto(b, r, stops.next().map(|s| s.1)) {
                    Ok(found) => went.found.extend(found),
                    Err(e) if a.partial => went.stuck = went.stuck.or_else(|| Some(vec![e.to_string()])),
                    Err(e) => return Err(e),
                }
                continue;
            }
            Stop::Name(n) if n == "back" => {
                if !r.back() {
                    return Err(Error::Refused("\"back\" has no corner or layer change to take back".into()));
                }
                continue;
            }
            Stop::Name(n) if n.starts_with("vias:") => {
                let (to, ends) = vias_at(b, n)?;
                r.place_vias(ends, to).map_err(Error::Refused)?;
                continue;
            }
            Stop::Name(n) if t.is_via() => {
                let to = match n.strip_prefix("via:") {
                    Some(to) => layer(b, &LayerArg::S(to.into()))?,
                    None => r.next_layer(),
                };
                r.switch_to(to).map_err(Error::Refused)?;
                continue;
            }
            Stop::Name(n) if pair_stop(r, n).map_err(Error::Refused)? => continue,
            Stop::Name(n) => (n.clone(), end_pad(b, r, n)?),
        };
        if r.finished() && !a.partial {
            return Err(Error::Refused(format!("pair {} is finished before {what}: leave out the stops after the pad it ends on, or put \"back\" before them to take that end back", r.pair().name)));
        }
        let last = r.aim(at);
        if !last.reached && !a.partial {
            let by = blocked_message(b, &last.blocked);
            if by.is_empty() && let Some(why) = crossed(b, r.pair(), last.starts, r.lands_at(at)) {
                return Err(Error::Refused(format!("pair {} could not reach {what} on {}: {why}", r.pair().name, layer_name(b, last.layer))));
            }
            let by = if by.is_empty() { "the room there is for two tracks and their gap".to_string() } else { by.join(", ") };
            return Err(Error::Refused(format!(
                "pair {} could not reach {what} on {}: blocked by {by}, {}. Put a point before it to go another way, add a \"via\" stop to use another layer, use \"mode\": \"shove\" to push other tracks aside, \"auto\" before a pad to let the pair find its own way there, or \"partial\": true to keep the part that fits",
                r.pair().name,
                layer_name(b, last.layer),
                if last.end == at { "it gets that far, but its tracks do not fit all the way there".to_string() } else { format!("it stops at {}", mm(last.end)) }
            )));
        }
        // Vias go where the pair is on its way to the point before them.
        if !a.to_points.get(i + 1).is_some_and(Stop::is_via) {
            r.fix();
        }
        went.stuck = went.stuck.or_else(|| (!last.reached).then(|| blocked(b, &last.blocked)));
    }
    Ok(went)
}

fn steer(s: &mut Session, a: Steer) -> Result<Value> {
    let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
    if a.to_points.is_empty() {
        return Err(Error::Refused("give at least one stop in `to_points` (a point [x, y], a pad \"U1.2\", a part \"U1\" or \"via\")".into()));
    }
    let l = a.layer.as_ref().map(|l| layer(b, l)).transpose()?;
    let opts = SteerOptions {
        mode: a.mode.unwrap_or_default(),
        corner: a.corner.unwrap_or_default(),
        width: a.width.map(|w| w.0),
        gap: a.gap.map(|w| w.0),
        via: a.via_size.as_deref().map(via_size).transpose().map_err(Error::Refused)?,
        via_spacing: a.via_spacing.map(|w| w.0),
        gather: a.gather.map(|w| w.0),
        arc_radius: a.arc_radius.map(|w| w.0),
        ground_vias: a.ground_vias,
        straight_on: a.straight_on,
    };
    let mut r = InteractivePair::start(b, &start_of(b, &a)?, l, opts).map_err(Error::Refused)?;
    let Went { stuck, found } = through(b, &mut r, &a)?;
    let pair = r.pair().clone();
    let ignores = a.mode == Some(Mode::Ignore) || a.to_points.iter().any(|t| matches!(t, Stop::Name(n) if n == "mode:ignore"));
    let proposal = r.commit();
    let thin = thin::stretches(b, &pair, &proposal, &a.asked_widths());
    let mut out = lay(s, a.board, &pair, &proposal, stuck, ignores)?;
    out["thin"] = json!(thin);
    if !found.is_empty() {
        out["found"] = json!(found);
    }
    Ok(out)
}

/// What the pair, on `b` now, crosses or is too near to, which only `ignores` lets it be.
fn gate(b: &pcb::Board, pair: &coppercraft_route::Pair, seen: &coppercraft_route::Checked, new: &[Id], ignores: bool) -> Result<Vec<String>> {
    let refuse = |what: &str| Err(Error::Refused(format!("pair {} was not laid, and nothing has changed: {what}. Put a point before that place to go another way, or move what is in the way", pair.name)));
    if let Some(open) = &seen.open {
        return refuse(open);
    }
    match seen.faults.as_slice() {
        [] => Ok(vec![]),
        faults if ignores => {
            let other = |v: &coppercraft_drc::Violation| {
                let by: Vec<_> = v.items.iter().filter(|i| !matches!(i, coppercraft_drc::ItemRef::Item(id) if new.contains(id))).cloned().collect();
                if by.is_empty() { vec![v.message.clone()] } else { blocked(b, &by) }
            };
            let mut seen = std::collections::HashSet::new();
            Ok(faults.iter().flat_map(other).filter(|n| seen.insert(n.clone())).collect())
        }
        faults => refuse(&faults.iter().take(3).map(|v| v.message.as_str()).collect::<Vec<_>>().join("; ")),
    }
}

/// Put the steered pair on the board, unless what it would be there is wrong. `stuck`: what was in
/// the way of the first stop it could not reach. `ignores`: it may cross other copper.
fn lay(s: &mut Session, board: usize, pair: &coppercraft_route::Pair, out: &PairProposal, stuck: Option<Vec<String>>, ignores: bool) -> Result<Value> {
    let parts = || [Some(&out.pos), Some(&out.neg), out.ground.as_ref()].into_iter().flatten();
    let ids: Vec<Id> = (0..out.ids_needed()).map(|_| s.project.new_id()).collect();
    let refill = (s.refill_pours, s.lists_stale_pours());
    let b = board_mut(s, board)?;
    let was = b.clone();
    let new = out.apply(b, &mut ids.into_iter());
    let seen = coppercraft_route::check_pair(&was, b, pair, out, &new);
    let crossed = gate(b, pair, &seen, &new, ignores)?;
    let pours = repour_crossed(b, &was, refill.0, refill.1)?;
    let nets = [pair.pos, pair.neg].map(|n| b.net_name(n).unwrap_or("?").to_string());
    let n = out.numbers;
    let [pn, nn] = nets.clone();
    Ok(json!({
        "ids": new.iter().map(|i| i.0).collect::<Vec<_>>(),
        "pair": pair.name,
        "nets": nets,
        "reached": stuck.is_none(),
        "finished": out.finished,
        "blocked": stuck.unwrap_or_default().into_iter().chain(crossed).collect::<Vec<_>>(),
        "warnings": seen.sizes,
        "ends": out.ends.map(|p| [p.x, p.y]),
        "layer": layer_name(b, out.layer),
        "width": n.width,
        "gap": n.gap,
        "impedance": n.impedance,
        "target": n.target,
        "vias": parts().map(|p| p.vias.len()).sum::<usize>(),
        "moved": out.pos.moved,
        "lengths": {pn: n.pos_length, nn: n.neg_length},
        "mismatch": n.difference,
        "tolerance": n.tolerance,
        "matched": n.tolerance.map(|t| n.difference <= t),
        "apart": n.apart,
        "apart_limit": n.apart_limit,
        "repoured": pours.repoured,
        "stale_pours": pours.stale,
    }))
}

cmd!(PCB_ROUTE_DIFF_PAIR, "pcb.route.diff_pair", "Interactive Differential Pair Routing", "Route a differential pair (USB D+ and D-) the way a person steers it with the mouse: both tracks go together from `from` to each of `to_points` in turn, at the width and gap the pair's rule or impedance profile gives on each layer. `from` is a pad (\"J1.2\"), both pads, a part (\"J1\"), or a point [x, y] on a pad, a via or the end of an unfinished pair, so a pair stopped half way can be carried on: it keeps the width and gap those tracks have, unless `width` or `gap` is given. A stop is a point (a corner), a pad or part to finish on, \"via\" to drop two vias together and carry on one layer down (\"via:bottom\" names the layer; \"vias:bottom@x,y,x,y\" puts the positive and negative via at exactly those nanometres), \"flip\" to put the bend at the other end (with `straight_on` true, as the app routes by hand, each leg carries straight on from the one before where it can, and a flip is for the next corner only), \"back\" to take the last corner or layer change back, or \"auto\" before the pad or part to finish on: the pair then finds its own way there over the whole board, changing layer where it must and as thin and with vias as small as its rules allow where it does not fit otherwise, and `found` gives the stops it took, to use or change in another call. The vias go where the pair is on its way to the point before them. A setting may also be a stop and holds from there on: \"width:0.2mm\", \"gap:0.15mm\", \"via_size:0.45mm/0.2mm\", \"via_spacing:0.6mm\", \"gather:1mm\" (how far from the pads the two tracks come together), \"mode:shove\", \"corner:arc45\", \"ground_vias:on\"; the same names set them from the start. `mode` is walkaround, shove, hug_push (around things, pushing only where there is no way around), stop or ignore (straight over other copper, which `blocked` then names). With `partial` a stop that cannot be reached is taken as far as it goes, and the next tried from there, instead of refused. The result has both lengths, the mismatch, the impedance against its target, how far the two run apart at pads and vias, `ends`, where to carry on from, in `thin` each stretch it laid thinner than its layer's usual width on its own (unless `width` or a \"width:\" stop asked for it), with layer, width, length, from and to, and in `warnings` the sizes asked for that a rule does not allow. Before it stays, the whole pair and all it pushed are checked against the board: a clearance, a short or an open end refuses it and changes nothing. Without `to_points`, but with `to`, it routes from part to part by itself, as pcb.route.auto_route.pair does.", edits: true,
    example: json!({"board": 0, "from": "J1", "to_points": [["12mm", "8mm"], "via:bottom", ["20mm", "8mm"], "via:top", "U1"], "pair": "D", "mode": "walkaround"}),
    run: |s, v| {
        if v.get("to_points").is_none() && v.get("to").is_some() {
            return (PCB_ROUTE_AUTO_PAIR.run)(s, v);
        }
        steer(s, params("pcb.route.diff_pair", v)?)
    });

/// One end of a pair: a component (`"J1"`) or its two pads, positive first (`["J1.A6", "J1.A7"]`).
#[derive(Deserialize, Clone)]
#[serde(untagged)]
pub(super) enum PairAt {
    Part(String),
    Pads([String; 2]),
}

impl PairAt {
    fn part(&self) -> &str {
        match self {
            PairAt::Part(d) => d,
            PairAt::Pads([p, _]) => p.split('.').next().unwrap_or(p),
        }
    }
}

/// Which pair to route: from `pair` (its name or one of its nets), `nets`, the pads given, or the
/// only pair that runs between the two parts.
pub(super) fn pick_pair(b: &pcb::Board, pair: Option<&str>, nets: Option<&[String; 2]>, from: &PairAt, to: &PairAt) -> Result<coppercraft_route::Pair> {
    let all = coppercraft_route::pairs(b);
    let name = |n: pcb::NetId| b.net_name(n).unwrap_or("?").to_string();
    let none = || "nets named like a pair (D+ and D-, USB_P and USB_N, DP and DN)".to_string();
    if let Some([p, n]) = nets {
        let id = |x: &str| b.net(x).ok_or_else(|| Error::Refused(format!("no net {x} on the board (update the PCB from the schematic)")));
        let (pos, neg) = (id(p)?, id(n)?);
        let found = all.iter().find(|q| q.pos == pos && q.neg == neg).cloned();
        return Ok(found.unwrap_or(coppercraft_route::Pair { name: p.trim_end_matches(['+', '-', 'P', 'N', '_']).to_string(), pos, neg }));
    }
    if let Some(q) = pair {
        return all.iter().find(|x| x.name == q || name(x.pos) == q || name(x.neg) == q).cloned().ok_or_else(|| {
            let have: Vec<String> = all.iter().map(|x| format!("{} ({}/{})", x.name, name(x.pos), name(x.neg))).collect();
            Error::Refused(format!("no differential pair {q}; the board has {} (or give `nets`: [positive, negative])", if have.is_empty() { format!("none: name the nets as {}", none()) } else { have.join(", ") }))
        });
    }
    if let PairAt::Pads([p, n]) = from {
        let (_, _, pn) = board_pad(b, p)?;
        let (_, _, nn) = board_pad(b, n)?;
        let (Some(pos), Some(neg)) = (pn, nn) else { return Err(Error::Refused(format!("{p} and {n} need nets (update the PCB from the schematic)"))) };
        return Ok(all.iter().find(|x| x.pos == pos && x.neg == neg).cloned().unwrap_or(coppercraft_route::Pair { name: name(pos), pos, neg }));
    }
    let fits: Vec<&coppercraft_route::Pair> = all.iter().filter(|x| coppercraft_route::pair_end(b, x, from.part()).is_ok() && coppercraft_route::pair_end(b, x, to.part()).is_ok()).collect();
    match fits.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(Error::Refused(format!("no differential pair runs between {} and {}: the pads need {} (or give `nets`)", from.part(), to.part(), none()))),
        many => Err(Error::Refused(format!("several pairs run between {} and {}: {}; say which with `pair`", from.part(), to.part(), many.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ")))),
    }
}

cmd!(PCB_ROUTE_AUTO_PAIR, "pcb.route.auto_route.pair", "Auto Route Pair", "Let CopperCraft route a differential pair (USB D+ and D-) side by side from one part to another: two tracks at the DiffPairsRouting rule's width and gap, going around other copper together, with short stubs into the pads. `from` and `to` are parts (\"J1\") or their two pads, positive first; the pair is found from net names (D+/D-, USB_P/USB_N, DP/DN), or name it with `pair` or `nets`. When a part has a pair net on two pads (USB-C's A6/B6 and A7/B7), the extra pads are tied in under it (`join_duplicates`, on by default): a same-layer link where there is room, else a stub to a via pair and a link on the other outer layer; the ties count towards the lengths. The result gives both lengths and the mismatch against the MatchedLengths rule's tolerance. To choose the way yourself, corner by corner and with layer changes, use pcb.route.diff_pair with `to_points`.", edits: true,
    example: json!({"board": 0, "from": "J1", "to": "U1", "pair": "D", "layer": "top"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, from: PairAt, to: PairAt, pair: Option<String>, nets: Option<[String; 2]>, width: Option<Len>, gap: Option<Len>, layer: Option<LayerArg>, #[serde(default)] through: Vec<P>, join_duplicates: Option<bool> }
        let a: A = params("pcb.route.auto_route.pair", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let pair = pick_pair(b, a.pair.as_deref(), a.nets.as_ref(), &a.from, &a.to)?;
        let end = |at: &PairAt| -> Result<coppercraft_route::PairEnd> {
            match at {
                PairAt::Part(d) => coppercraft_route::pair_end(b, &pair, d).map_err(Error::Refused),
                PairAt::Pads([p, n]) => Ok(coppercraft_route::PairEnd { pos: p.clone(), neg: n.clone() }),
            }
        };
        let (ea, eb) = (end(&a.from)?, end(&a.to)?);
        let opts = coppercraft_route::PairOptions { width: a.width.map(|w| w.0), gap: a.gap.map(|g| g.0), layer: a.layer.as_ref().map(|l| layer(b, l)).transpose()?, through: a.through.iter().map(|p| p.pt()).collect() };
        let r = coppercraft_route::route_pair(b, &pair, &ea, &eb, &opts).map_err(Error::Refused)?;
        let mut work = b.clone();
        let was = work.clone();
        let ids: Vec<Id> = (0..r.ids_needed()).map(|_| s.project.new_id()).collect();
        let mut new = r.apply(&mut work, &mut ids.into_iter());
        let mut ties = vec![];
        if a.join_duplicates != Some(false) {
            for des in [a.from.part(), a.to.part()] {
                let t = coppercraft_route::join_duplicates(&work, &r.pair, des, r.layer, r.width).map_err(Error::Refused)?;
                let ids: Vec<Id> = (0..t.ids_needed()).map(|_| s.project.new_id()).collect();
                new.extend(t.apply(&mut work, &mut ids.into_iter()));
                let name = |n| work.net_name(n).unwrap_or("?").to_string();
                ties.extend(t.ties.iter().map(|x| json!({"pad": x.pad, "at": [x.at.x, x.at.y], "net": name(x.net), "length": x.length, "vias": x.vias.len()})));
            }
        }
        gate(&work, &r.pair, &coppercraft_route::check_route(&was, &work, &r, &new), &new, false)?;
        let refill = (s.refill_pours, s.lists_stale_pours());
        let b = board_mut(s, a.board)?;
        *b = work;
        let pours = repour_crossed(b, &was, refill.0, refill.1)?;
        let (pn, nn) = (b.net_name(r.pair.pos).unwrap_or("?").to_string(), b.net_name(r.pair.neg).unwrap_or("?").to_string());
        let (lp, ln) = (coppercraft_drc::net_length(b, r.pair.pos), coppercraft_drc::net_length(b, r.pair.neg));
        let mismatch = (lp - ln).abs();
        Ok(json!({
            "ids": new.iter().map(|i| i.0).collect::<Vec<_>>(),
            "pair": r.pair.name,
            "nets": [pn, nn],
            "pads": {"from": [ea.pos, ea.neg], "to": [eb.pos, eb.neg]},
            "layer": layer_name(b, r.layer),
            "width": r.width,
            "gap": r.gap,
            "lengths": {pn: lp, nn: ln},
            "mismatch": mismatch,
            "tolerance": r.tolerance,
            "matched": r.tolerance.map(|t| mismatch <= t),
            "ties": ties,
            "thin": json!([]),
            "repoured": pours.repoured,
            "stale_pours": pours.stale,
        }))
    });

cmd!(PCB_ROUTE_DIFF_PAIRS_ALL, "pcb.route.diff_pairs_all", "Route Differential Pairs", "Route several differential pairs (a USB hub's upstream and downstream ports) and find an order that fits them all: a pair that is blocked by one routed before it is moved to the front and the lot is routed again. Each entry of `routes` takes the params of pcb.route.auto_route.pair (`from`, `to`, and optionally `pair`, `nets`, `through`, `layer`); `width`, `gap`, `layer` and `join_duplicates` at the top apply to every entry that does not set its own. The result lists each pair's result in the order given and `order`, the order that worked.", edits: true,
    example: json!({"board": 0, "routes": [{"from": "J1", "to": "U1", "pair": "UP_D"}, {"from": "J2", "to": "U1", "pair": "DN1_D"}]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, routes: Vec<serde_json::Map<String, Value>>, width: Option<Value>, gap: Option<Value>, layer: Option<Value>, join_duplicates: Option<bool> }
        let a: A = params("pcb.route.diff_pairs_all", v)?;
        if a.routes.is_empty() {
            return Err(Error::Refused("no `routes` given: list the pairs as [{\"from\": \"J1\", \"to\": \"U1\"}, ...]".into()));
        }
        let jobs: Vec<Value> = a
            .routes
            .iter()
            .map(|r| {
                let mut r = r.clone();
                r.insert("board".into(), json!(a.board));
                for (k, d) in [("width", &a.width), ("gap", &a.gap), ("layer", &a.layer), ("join_duplicates", &a.join_duplicates.map(Value::from))] {
                    if let Some(d) = d {
                        r.entry(k).or_insert_with(|| d.clone());
                    }
                }
                Value::Object(r)
            })
            .collect();
        let what = |k: usize| {
            let j = &jobs[k];
            let name = j.get("pair").and_then(Value::as_str).map(|p| format!("pair {p}")).unwrap_or_else(|| format!("entry {k}"));
            let end = |x: &Value| x.as_str().map(String::from).unwrap_or_else(|| x.to_string());
            format!("{name} from {} to {}", end(&j["from"]), end(&j["to"]))
        };
        let saved = s.project.clone();
        let mut order: Vec<usize> = (0..jobs.len()).collect();
        let mut tried: Vec<Vec<usize>> = vec![];
        loop {
            s.project = saved.clone();
            let mut out: Vec<Option<Value>> = vec![None; jobs.len()];
            let mut failed = None;
            for &k in &order {
                match (PCB_ROUTE_AUTO_PAIR.run)(s, jobs[k].clone()) {
                    Ok(r) => out[k] = Some(r),
                    Err(e) => {
                        failed = Some((k, e));
                        break;
                    }
                }
            }
            let Some((k, e)) = failed else {
                let ids: Vec<Value> = out.iter().flatten().flat_map(|r| r["ids"].as_array().cloned().unwrap_or_default()).collect();
                return Ok(json!({"routes": out, "order": order, "ids": ids}));
            };
            tried.push(order.clone());
            // Blocked by the ones before it: route it first. Blocked when first, or every order
            // tried: give up and say which pair.
            let blocked_alone = order[0] == k;
            order.retain(|&x| x != k);
            order.insert(0, k);
            if blocked_alone || tried.contains(&order) || tried.len() > jobs.len() * jobs.len() {
                s.project = saved;
                let why = if blocked_alone { "even when routed first" } else { "in every order tried" };
                return Err(Error::Refused(format!("{} does not fit {why}: {e} (move parts, or steer that pair yourself with pcb.route.diff_pair and `to_points`)", what(k))));
            }
        }
    });

#[cfg(test)]
#[path = "pcb_pair_tests.rs"]
mod tests;
