//! Routing with coppercraft-route: pad to pad, and the interactive router driven by a list of points.

use super::board::{LayerArg, layer};
use super::design::board_pad;
use super::tuning::{apply_run, apply_tuned};
use super::{Len, P, board_mut};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::geom::{Coord, Point, mm as nm_of_mm, pt};
use coppercraft_model::tuning::{TargetFrom, TuningCorners, TuningSize};
use coppercraft_model::{Id, pcb};
use coppercraft_route::{Corner, InteractiveRoute, ItemRef, Mode, Options, PatternOptions, Proposal, Start};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_ROUTE, &PCB_ROUTE_INTERACTIVE, &PCB_ROUTE_DIFF_PAIR, &PCB_ROUTE_DIFF_PAIRS_ALL, &PCB_TUNE_LENGTH, &PCB_FANOUT]
}

/// A stop: a point, a pad (`"R1.2"`), `"via"` / `"via:bottom"` to change layer, `"flip"`, or a size (see [`size_stop`]).
#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum Stop {
    At(P),
    Name(String),
}

/// A `"width:0.3mm"` stop sets the track width from there on, `"via_size:0.6mm/0.3mm"` the via
/// (diameter/hole) of later layer changes. False when `stop` is neither.
pub fn size_stop(r: &mut InteractiveRoute, stop: &str) -> std::result::Result<bool, String> {
    let len = |t: &str| super::parse_len(t).filter(|w| *w > 0);
    if let Some(w) = stop.strip_prefix("width:") {
        r.set_width(len(w).ok_or_else(|| format!("`{w}` is not a track width (try \"width:0.3mm\")"))?);
    } else if let Some(v) = stop.strip_prefix("via_size:") {
        let via = v.split_once('/').and_then(|(d, h)| Some((len(d)?, len(h)?))).filter(|(d, h)| h < d);
        r.set_via(via.ok_or_else(|| format!("`{v}` is not a via diameter and a smaller hole (try \"via_size:0.6mm/0.3mm\")"))?);
    } else {
        return Ok(false);
    }
    Ok(true)
}

fn mm(p: Point) -> String {
    format!("({:.3}, {:.3}) mm", p.x as f64 / 1e6, p.y as f64 / 1e6)
}

fn layer_name(b: &pcb::Board, l: pcb::Layer) -> String {
    let last = b.stack.copper_count().max(2) as u8 - 1;
    match l {
        pcb::Layer::Copper(0) => "the top layer".into(),
        pcb::Layer::Copper(n) if n == last => "the bottom layer".into(),
        pcb::Layer::Copper(n) => format!("inner layer {n}"),
        l => l.word(),
    }
}

/// What a blocker is, in words: "R3.1", "track 42 (GND)".
pub(super) fn name_of(b: &pcb::Board, r: &ItemRef) -> String {
    let keepout = |k: &pcb::Kind| matches!(coppercraft_shapes::Role::drawn(k), Some((_, coppercraft_shapes::Role::KeepOut)));
    match r {
        ItemRef::Pad { designator, pad } => format!("{designator}.{pad}"),
        ItemRef::Part { designator, id } => {
            let keepout = b.components.iter().filter(|c| &c.designator == designator).flat_map(|c| &c.footprint.items).any(|i| i.id == *id && keepout(&i.kind));
            format!("{designator}'s {}", if keepout { "keepout" } else { "copper" })
        }
        ItemRef::Item(id) => match b.items.iter().find(|i| i.id == *id) {
            Some(i) => {
                let kind = match &i.kind {
                    k if keepout(k) => "keepout",
                    pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } => "track",
                    pcb::Kind::Via(_) => "via",
                    pcb::Kind::Pad(_) => "pad",
                    pcb::Kind::Region { kind: pcb::RegionKind::BoardCutout, .. } => "board cutout",
                    _ => "copper",
                };
                let net = i.net.and_then(|n| b.net_name(n)).map(|n| format!(" ({n})")).unwrap_or_default();
                format!("{kind} {}{net}", id.0)
            }
            None => format!("item {}", id.0),
        },
    }
}

fn blocked(b: &pcb::Board, p: &Proposal) -> Vec<String> {
    let mut v: Vec<String> = p.blocked.iter().map(|r| name_of(b, r)).collect();
    v.dedup();
    v
}

fn not_reached(b: &pcb::Board, what: &str, p: &Proposal) -> Error {
    let by = blocked(b, p);
    let by = if by.is_empty() { "the board edge or a keepout".to_string() } else { by.join(", ") };
    Error::Refused(format!(
        "could not reach {what} on {}: blocked by {by}, the route stops at {}. Add a `through` point around it, try another layer, or use \"mode\": \"shove\" to push other tracks aside",
        layer_name(b, p.layer),
        mm(p.end)
    ))
}

/// Commit the route onto the board, with `replace` in place of the older routing between the same
/// places; the result lists the new ids, what was pushed and what was removed.
fn finish(s: &mut Session, board: usize, r: InteractiveRoute, replace: bool) -> Result<Value> {
    let net = r.net();
    let ch = r.commit();
    let ids: Vec<Id> = (0..ch.ids_needed()).map(|_| s.project.new_id()).collect();
    let (refill, listed) = (s.refill_pours, s.lists_stale_pours());
    let b = board_mut(s, board)?;
    let was = b.clone();
    let new = ch.apply(b, &mut ids.into_iter());
    // Without the new pieces of the tracks it pushed.
    let own: Vec<Id> = b.items.iter().filter(|i| i.net == net && new.contains(&i.id)).map(|i| i.id).collect();
    let old = if replace { super::routeclean::auto::replaced(s, board, &own)? } else { Default::default() };
    let b = board_mut(s, board)?;
    let pours = repour_crossed(b, &was, refill, listed)?;
    let net = net.and_then(|n| b.net_name(n));
    Ok(json!({
        "replaced": old.ids,
        "kept_nets": net.filter(|_| old.kept).into_iter().collect::<Vec<_>>(),
        "repoured": pours.repoured,
        "stale_pours": pours.stale,
        "ids": new.iter().map(|i| i.0).collect::<Vec<_>>(),
        "tracks": ch.tracks.len() + ch.arcs.len(),
        "vias": ch.vias.len(),
        "moved": ch.moved,
        "end": [ch.end.x, ch.end.y],
    }))
}

/// The out-of-date pours that what was done since `was` changed the surroundings of, repoured when
/// `refill` says so, else named in `stale`. One out of date for its own reasons is in neither list.
/// Nothing is worked out when no reply is to name them (`listed`, [`Session::lists_stale_pours`]).
pub(super) fn repour_crossed(b: &mut pcb::Board, was: &pcb::Board, refill: bool, listed: bool) -> Result<super::pour::Touched> {
    if !listed {
        return Ok(Default::default());
    }
    let new = coppercraft_pour::stale_since(b, was);
    let mut ids = coppercraft_pour::pour_ids(b);
    ids.retain(|id| new.contains(id));
    let mut done = super::pour::touch(b, ids, refill)?;
    if !done.repoured.is_empty() {
        done.stale = coppercraft_pour::stale_since(b, was).iter().map(|i| i.0).collect();
    }
    Ok(done)
}

fn options(mode: Option<Mode>, corner: Option<Corner>, width: Option<Len>) -> Options {
    Options { mode: mode.unwrap_or_default(), corner: corner.unwrap_or_default(), width: width.map(|w| w.0), keep_points: true, ..Default::default() }
}

/// Check a destination pad: same net as the route, and on the route's layer (or through).
fn check_pad(b: &pcb::Board, r: &InteractiveRoute, from: &str, to: &str) -> Result<Point> {
    let (q, ql, qn) = board_pad(b, to)?;
    if qn != r.net() {
        let name = |n: Option<pcb::NetId>| n.and_then(|n| b.net_name(n)).unwrap_or("no net").to_string();
        return Err(Error::Refused(format!("{from} is on {} but {to} is on {}", name(r.net()), name(qn))));
    }
    if ql != pcb::Layer::MultiLayer && ql != r.layer() {
        return Err(Error::Refused(format!("{to} is not on that layer ({to} is on {}, the route on {}): add a \"via\" stop first", layer_name(b, ql), layer_name(b, r.layer()))));
    }
    Ok(q)
}

cmd!(PCB_ROUTE, "pcb.route", "Route", "Route a track between two pads (\"R1.2\") that are on the same net, through any `through` points. The track goes around other copper at the clearance rules (`mode`: walkaround, or shove to push other nets' tracks and vias aside), with 45 degree corners. Width defaults to the Width rule's preferred width. A `through` entry may also be \"via\" (drop a via and carry on one layer down) or \"via:bottom\"; when the `to` pad is on another layer than the route, a via is put next to it by itself. The new route replaces the old way between the same places: its tracks, and vias only it used, go or are cut back to where the new route leaves them, and are listed in `replaced`. Branches, connections by way of another pad, rings, meshes, stubs and vias in a pour or plane of the net stay. A net that would lose a connection, or could because a pour of it is out of date or a pour of another net over it can take its copper at the next repour, keeps all its routing and is named in `kept_nets`; so does one whose old way holds a pour off that could then take copper from a pour of a third net. `remove_loops` false keeps both ways.", edits: true,
    example: json!({"board": 0, "from": "R1.2", "to": "D1.2", "width": "0.25mm", "layer": 0, "mode": "walkaround"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, from: String, to: String, width: Option<Len>, layer: Option<LayerArg>, #[serde(default)] through: Vec<Stop>, mode: Option<Mode>, corner: Option<Corner>, remove_loops: Option<bool> }
        let a: A = params("pcb.route", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let (_, pl, pn) = board_pad(b, &a.from)?;
        let (q, ql, qn) = board_pad(b, &a.to)?;
        if pn != qn {
            let name = |n: Option<pcb::NetId>| n.and_then(|n| b.net_name(n)).unwrap_or("no net").to_string();
            return Err(Error::Refused(format!("{} is on {} but {} is on {}", a.from, name(pn), a.to, name(qn))));
        }
        let l = match (&a.layer, pl, ql) {
            (Some(l), _, _) => layer(b, l)?,
            (None, l @ pcb::Layer::Copper(_), _) | (None, _, l @ pcb::Layer::Copper(_)) => l,
            _ => pcb::Layer::Copper(0),
        };
        if pl != pcb::Layer::MultiLayer && pl != l {
            return Err(Error::Refused(format!("{} is not on that layer ({} is on {}): start on its layer, and the route drops a via near {} by itself", a.from, a.from, layer_name(b, pl), a.to)));
        }
        // The route from the start through every `through` stop; run again for each via spot tried.
        let run = || -> Result<InteractiveRoute> {
            let mut r = InteractiveRoute::start(b, Start::Pad(a.from.clone()), Some(l), options(a.mode, a.corner, a.width)).map_err(Error::Refused)?;
            for t in &a.through {
                match t {
                    Stop::At(t) => {
                        let p = r.move_to(t.pt());
                        if !p.reached {
                            return Err(not_reached(b, &format!("the through point {}", mm(t.pt())), &p));
                        }
                        r.fix();
                    }
                    Stop::Name(n) if n == "via" || n.starts_with("via:") => {
                        let res = match n.strip_prefix("via:") {
                            Some(to) => r.switch_to(layer(b, &LayerArg::S(to.into()))?),
                            None => r.switch_layer(),
                        };
                        res.map_err(|e| Error::Refused(format!("{e} (move the through point before the via)")))?;
                    }
                    Stop::Name(n) => return Err(Error::Refused(format!("`through` takes points [x, y], \"via\" or \"via:<layer>\", not \"{n}\""))),
                }
            }
            Ok(r)
        };
        let r = run()?;
        let r = match ql {
            pcb::Layer::Copper(_) if ql != r.layer() => {
                // Drop a via next to the pad: rings of spots around it, nearest ring first, and in a
                // ring the spots facing the route first.
                let (vd, from) = (r.via().0 as f64, r.anchor());
                let mut spots = vec![];
                for k in 2..=8 {
                    let d = vd * k as f64 / 2.0;
                    let mut ring: Vec<Point> = (0..12).map(|i| (i as f64 * std::f64::consts::PI / 6.0).sin_cos()).map(|(sn, cs)| pt(q.x + (cs * d) as Coord, q.y + (sn * d) as Coord)).collect();
                    ring.sort_by_key(|c| (c.x - from.x).abs().max((c.y - from.y).abs()) + (c.x - from.x).abs().min((c.y - from.y).abs()) / 2);
                    spots.extend(ring);
                }
                let (mut last, mut found, mut why) = (None, None, String::new());
                for c in spots {
                    let mut r = run()?;
                    let p = r.move_to(c);
                    if !p.reached {
                        last = Some(p);
                        continue;
                    }
                    r.fix();
                    if let Err(e) = r.switch_to(ql) {
                        why = format!(" ({e})");
                        continue;
                    }
                    let p = r.move_to(q);
                    if p.reached {
                        found = Some(r);
                        break;
                    }
                    last = Some(p);
                }
                match (found, last) {
                    (Some(r), _) => r,
                    (None, Some(p)) => return Err(not_reached(b, &format!("{} (with a via next to it, as it is on {})", a.to, layer_name(b, ql)), &p)),
                    (None, None) => return Err(Error::Refused(format!("no room for a via next to {} to reach {}{why}: add a \"via\" `through` stop where there is room", a.to, layer_name(b, ql)))),
                }
            }
            _ => {
                let mut r = r;
                let q = check_pad(b, &r, &a.from, &a.to)?;
                let p = r.move_to(q);
                if !p.reached {
                    return Err(not_reached(b, &a.to, &p));
                }
                r
            }
        };
        finish(s, a.board, r, a.remove_loops.unwrap_or(true))
    });

cmd!(PCB_ROUTE_INTERACTIVE, "pcb.route.interactive", "Interactive Routing", "Route the way a person does with the mouse: start at a pad (\"R1.2\") or a point, then go to each of `to_points` in turn (points, pads, or \"via\" to drop a via and carry on on the next signal layer down (never an internal plane), \"via:top\" for a given layer). `mode` is walkaround (go around other copper), shove (push other nets' tracks and vias aside), stop (stop short of the first obstacle) or ignore. `corner` is \"45\", \"arc45\" (45 degrees with arcs), \"90\", \"arc90\" or \"any\"; `arc_radius` sizes the arcs (default four track widths). A \"flip\" stop swaps the two legs of each later corner, so the bend sits at the other end (Space while routing). A \"width:0.3mm\" stop sets the track width from there on and \"via_size:0.6mm/0.3mm\" the diameter and hole of later vias (Shift+W and Shift+V while routing); what came before keeps its size. With `partial` the route is kept up to where it got stuck instead of refused. As with `pcb.route`, the new route replaces the old way between the same places (Altium: Automatically Remove Loops) and lists it in `replaced`; `remove_loops` false keeps both.", edits: true,
    example: json!({"board": 0, "from": "R1.2", "to_points": [["12mm", "8mm"], "via", "D1.2"], "mode": "shove", "corner": "45"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, from: Stop, layer: Option<LayerArg>, to_points: Vec<Stop>, mode: Option<Mode>, corner: Option<Corner>, width: Option<Len>, arc_radius: Option<Len>, #[serde(default)] partial: bool, remove_loops: Option<bool> }
        let a: A = params("pcb.route.interactive", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let l = a.layer.as_ref().map(|l| layer(b, l)).transpose()?;
        let (start, from) = match &a.from {
            Stop::At(p) => (Start::Point(p.pt()), mm(p.pt())),
            Stop::Name(n) => {
                board_pad(b, n)?;
                (Start::Pad(n.clone()), n.clone())
            }
        };
        if a.to_points.is_empty() {
            return Err(Error::Refused("give at least one point in `to_points` (a point [x, y], a pad \"R1.2\" or \"via\")".into()));
        }
        let mut r = InteractiveRoute::start(b, start, l, Options { arc_radius: a.arc_radius.map(|w| w.0), ..options(a.mode, a.corner, a.width) }).map_err(Error::Refused)?;
        let mut last = r.proposal();
        for t in &a.to_points {
            let (what, at) = match t {
                Stop::At(p) => (mm(p.pt()), p.pt()),
                Stop::Name(n) if n == "flip" => {
                    r.flip_corner();
                    continue;
                }
                Stop::Name(n) if n == "via" || n.starts_with("via:") => {
                    let res = match n.strip_prefix("via:") {
                        Some(to) => r.switch_to(layer(b, &LayerArg::S(to.into()))?),
                        None => r.switch_layer(),
                    };
                    res.map_err(|e| Error::Refused(format!("{e} (move the via point, or route further before the via)")))?;
                    last = r.proposal();
                    continue;
                }
                Stop::Name(n) if size_stop(&mut r, n).map_err(Error::Refused)? => continue,
                Stop::Name(n) => (n.clone(), check_pad(b, &r, &from, n)?),
            };
            last = r.move_to(at);
            if !last.reached {
                if a.partial {
                    break;
                }
                return Err(not_reached(b, &what, &last));
            }
            r.fix();
        }
        let blocked = blocked(b, &last);
        let reached = last.reached;
        let mut out = finish(s, a.board, r, a.remove_loops.unwrap_or(true))?;
        out["reached"] = json!(reached);
        out["blocked"] = json!(blocked);
        Ok(out)
    });

/// One SMD pad to fan out: its reference, world centre, outward direction (degrees) and the
/// half-extent function's inputs (size, world angle).
struct FanPad {
    name: String,
    at: Point,
    layer: pcb::Layer,
    out: Option<f64>,
    size: Point,
    angle: f64,
}

/// Half the pad's extent along direction `deg` (a rectangle's support distance).
fn half_extent(p: &FanPad, deg: f64) -> f64 {
    let a = (deg - p.angle).to_radians();
    (a.cos().abs() * p.size.x as f64 + a.sin().abs() * p.size.y as f64) / 2.0
}

cmd!(PCB_FANOUT, "pcb.fanout", "Fan Out", "Fan out the SMD pads of one net (for example GND) with a short track and a via each, so the net can drop to a plane or the other side. Limit it to a `component` (\"U1\") or a list of `pads`; `layer` is where the via leads (default: the other side). Each stub goes straight out from the part (away from the middle of its pads, never in under it), at 45 degree steps, and keeps the clearance rules, hole to hole too (against every hole and slot, its own net's as well); pads with no room are listed in `skipped` with why the outward stub did not fit. With `via_in_pad` the via goes in the middle of each pad instead, with no stub (a QFN's exposed pad, fine-pitch parts). Pours the new vias cross are repoured.", edits: true,
    example: json!({"board": 0, "net": "GND", "component": "U1", "layer": "bottom"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, net: String, component: Option<String>, #[serde(default)] pads: Vec<String>, layer: Option<LayerArg>, gap: Option<Len>, width: Option<Len>, #[serde(default)] via_in_pad: bool }
        let a: A = params("pcb.fanout", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let net = b.net(&a.net).ok_or_else(|| Error::Refused(format!("no net {} on the board (pcb.update_from_schematic, or check the name)", a.net)))?;
        if let Some(c) = &a.component
            && !b.components.iter().any(|x| &x.designator == c)
        {
            return Err(Error::Refused(format!("no component {c} on the board (update the PCB first)")));
        }
        let mut list = vec![];
        let copper = b.stack.copper_count().max(2) as u8;
        for c in &b.components {
            if a.component.as_ref().is_some_and(|d| d != &c.designator) {
                continue;
            }
            // The middle of the part's pads: a footprint's origin may sit on pin 1.
            let pads = c.footprint.items.iter().filter_map(|it| if let pcb::Kind::Pad(pad) = &it.kind { Some(c.placement.apply(pad.at)) } else { None });
            let (lo, hi) = pads.fold((pt(Coord::MAX, Coord::MAX), pt(Coord::MIN, Coord::MIN)), |(lo, hi), q| (pt(lo.x.min(q.x), lo.y.min(q.y)), pt(hi.x.max(q.x), hi.y.max(q.y))));
            let centre = if lo.x <= hi.x { pt(lo.x / 2 + hi.x / 2, lo.y / 2 + hi.y / 2) } else { c.placement.at };
            for it in &c.footprint.items {
                let pcb::Kind::Pad(pad) = &it.kind else { continue };
                let name = format!("{}.{}", c.designator, pad.name);
                if pad.net.or(it.net) != Some(net) || pad.hole.is_some() || !matches!(pad.layer, pcb::Layer::Copper(_)) || (!a.pads.is_empty() && !a.pads.contains(&name)) {
                    continue;
                }
                let at = c.placement.apply(pad.at);
                let d = at - centre;
                let angle = if c.bottom() { c.placement.rotation - pad.angle } else { c.placement.rotation + pad.angle };
                let mut out = (d.x != 0 || d.y != 0).then(|| (d.y as f64).atan2(d.x as f64).to_degrees());
                // A long pad (a row of an IC) fans out along its length, away from the part.
                if let Some(o) = out
                    && pad.size.x != pad.size.y
                {
                    let long = if pad.size.x > pad.size.y { angle } else { angle + 90.0 };
                    let along = (o - long).to_radians().cos();
                    out = Some(if along >= 0.0 { long } else { long + 180.0 });
                }
                let layer = c.board_layer(pad.layer, copper as usize);
                list.push(FanPad { name, at, layer, out, size: pad.size, angle });
            }
        }
        for want in &a.pads {
            if !list.iter().any(|p| &p.name == want) {
                board_pad(b, want)?;
                return Err(Error::Refused(format!("{want} is not an SMD pad on {}", a.net)));
            }
        }
        if list.is_empty() {
            let whose = a.component.as_deref().map_or("any component".to_string(), |c| c.to_string());
            return Err(Error::Refused(format!("{whose} has no SMD pads on {} to fan out", a.net)));
        }
        let gap: Coord = a.gap.map_or(nm_of_mm(0.25), |g| g.0);
        let mut work = b.clone();
        let was = work.clone();
        let mut ids = vec![];
        let mut fanned = vec![];
        let mut skipped = vec![];
        // Routes start at a pad's position, not its name: two pads can share one (a connector shell).
        for p in &list {
            // Already connected: a track of the net ends on the pad centre.
            if work.items.iter().any(|i| i.net == Some(net) && matches!(i.kind, pcb::Kind::Track { a, b, .. } if a == p.at || b == p.at)) {
                // Once per name: a connector's two GND pads are one line, not two the same.
                let row = json!({"pad": p.name, "why": "already has a track"});
                if !skipped.contains(&row) {
                    skipped.push(row);
                }
                continue;
            }
            let mut done = None;
            let mut why = String::new();
            let target = |r: &InteractiveRoute, work: &pcb::Board| -> Result<pcb::Layer> {
                Ok(match &a.layer {
                    Some(l) => layer(work, l)?,
                    None => {
                        let last = pcb::Layer::Copper(work.stack.copper_count().max(2) as u8 - 1);
                        if r.layer() == pcb::Layer::Copper(0) { last } else { pcb::Layer::Copper(0) }
                    }
                })
            };
            if a.via_in_pad {
                let mut r = InteractiveRoute::start(&work, Start::Point(p.at), Some(p.layer), Options { mode: Mode::Stop, net: Some(net), width: a.width.map(|w| w.0), ..Default::default() }).map_err(Error::Refused)?;
                let t = target(&r, &work)?;
                match r.end_in_via(t) {
                    Ok(_) => done = Some(r.commit()),
                    Err(e) => why = e,
                }
            }
            let base = p.out.map_or(0.0, |o| (o / 45.0).round() * 45.0);
            // Out from the part only: in under it are the other pads (a QFN's exposed pad).
            let dirs: &[f64] = if p.out.is_some() { &[0.0, 45.0, -45.0, 90.0, -90.0] } else { &[0.0, 45.0, -45.0, 90.0, -90.0, 135.0, -135.0, 180.0] };
            'dirs: for &k in if a.via_in_pad { &[][..] } else { dirs } {
                let dir = base + k;
                let u = (dir.to_radians().cos(), dir.to_radians().sin());
                for extra in [0.0, 0.25, 0.5, 1.0] {
                    let mut r = InteractiveRoute::start(&work, Start::Point(p.at), Some(p.layer), Options { mode: Mode::Stop, net: Some(net), width: a.width.map(|w| w.0), ..Default::default() }).map_err(Error::Refused)?;
                    let reach = half_extent(p, dir) + gap as f64 + nm_of_mm(extra) as f64;
                    // Diagonal steps land on whole nanometres at 45 degrees.
                    let step = |x: f64| (x / 1000.0).round() as i64 * 1000;
                    let len = reach + r.via().0 as f64 / 2.0;
                    let to = if (dir / 45.0).round() as i64 % 2 != 0 {
                        let k = step(len / std::f64::consts::SQRT_2);
                        p.at + pt(k * u.0.signum() as i64, k * u.1.signum() as i64)
                    } else {
                        p.at + pt(step(len * u.0), step(len * u.1))
                    };
                    let prop = r.move_to(to);
                    if !prop.reached || prop.tracks.len() != 1 {
                        if why.is_empty() {
                            why = format!("going out: blocked by {}", blocked(&work, &prop).join(", "));
                        }
                        continue;
                    }
                    r.fix();
                    let t = target(&r, &work)?;
                    if let Err(e) = r.end_in_via(t) {
                        if why.is_empty() {
                            why = format!("going out: {e}");
                        }
                        continue;
                    }
                    done = Some(r.commit());
                    break 'dirs;
                }
            }
            match done {
                Some(ch) => {
                    let new: Vec<Id> = (0..ch.ids_needed()).map(|_| s.project.new_id()).collect();
                    ids.extend(ch.apply(&mut work, &mut new.into_iter()).into_iter().map(|i| i.0));
                    fanned.push(p.name.clone());
                }
                None if a.via_in_pad => skipped.push(json!({"pad": p.name, "why": why})),
                None => skipped.push(json!({"pad": p.name, "why": format!("{why} (or try \"via_in_pad\": true)")})),
            }
        }
        if fanned.is_empty() {
            return Err(Error::Refused(format!("no pad on {} could be fanned out: {}. Move the part, or route these pads by hand", a.net, skipped.iter().map(|x| format!("{} ({})", x["pad"].as_str().unwrap_or(""), x["why"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(", "))));
        }
        let pours = repour_crossed(&mut work, &was, s.refill_pours, s.lists_stale_pours())?;
        *board_mut(s, a.board)? = work;
        Ok(json!({"ids": ids, "fanned": fanned, "skipped": skipped, "repoured": pours.repoured, "stale_pours": pours.stale}))
    });


/// One end of a pair: a component (`"J1"`) or its two pads, positive first (`["J1.A6", "J1.A7"]`).
#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum PairAt {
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
fn pick_pair(b: &pcb::Board, pair: Option<&str>, nets: Option<&[String; 2]>, from: &PairAt, to: &PairAt) -> Result<coppercraft_route::Pair> {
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

cmd!(PCB_ROUTE_DIFF_PAIR, "pcb.route.diff_pair", "Interactive Differential Pair Routing", "Route a differential pair (USB D+ and D-) side by side from one part to another: two tracks at the DiffPairsRouting rule's width and gap, going around other copper together, with short stubs into the pads. `from` and `to` are parts (\"J1\") or their two pads, positive first; the pair is found from net names (D+/D-, USB_P/USB_N, DP/DN), or name it with `pair` or `nets`. When a part has a pair net on two pads (USB-C's A6/B6 and A7/B7), the extra pads are tied in under it (`join_duplicates`, on by default): a same-layer link where there is room, else a stub to a via pair and a link on the other outer layer; the ties count towards the lengths. The result gives both lengths and the mismatch against the MatchedLengths rule's tolerance.", edits: true,
    example: json!({"board": 0, "from": "J1", "to": "U1", "pair": "D", "layer": "top"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, from: PairAt, to: PairAt, pair: Option<String>, nets: Option<[String; 2]>, width: Option<Len>, gap: Option<Len>, layer: Option<LayerArg>, #[serde(default)] through: Vec<P>, join_duplicates: Option<bool> }
        let a: A = params("pcb.route.diff_pair", v)?;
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
        let (refill, listed) = (s.refill_pours, s.lists_stale_pours());
        let b = board_mut(s, a.board)?;
        *b = work;
        let pours = repour_crossed(b, &was, refill, listed)?;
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
            "repoured": pours.repoured,
            "stale_pours": pours.stale,
        }))
    });

cmd!(PCB_ROUTE_DIFF_PAIRS_ALL, "pcb.route.diff_pairs_all", "Route Differential Pairs", "Route several differential pairs (a USB hub's upstream and downstream ports) and find an order that fits them all: a pair that is blocked by one routed before it is moved to the front and the lot is routed again. Each entry of `routes` takes the params of pcb.route.diff_pair (`from`, `to`, and optionally `pair`, `nets`, `through`, `layer`); `width`, `gap`, `layer` and `join_duplicates` at the top apply to every entry that does not set its own. The result lists each pair's result in the order given and `order`, the order that worked.", edits: true,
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
                match (PCB_ROUTE_DIFF_PAIR.run)(s, jobs[k].clone()) {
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
                return Err(Error::Refused(format!("{} does not fit {why}: {e} (move parts, or route that pair alone with pcb.route.diff_pair and `through` points)", what(k))));
            }
        }
    });

/// The length net `n` must reach under `g`, when the group has it.
fn goal_in(g: &coppercraft_drc::LengthGroup, n: pcb::NetId) -> Result<Option<Coord>> {
    let refused = |e| Error::Refused(format!("rule {} matches nets by delay, which is not known on this board: {e}; or give a `target` length", g.rule));
    g.net(n).map(|x| x.target.clone().map_err(refused)).transpose()
}

/// The length the MatchedLengths rules bring net `n` up to, when one covers it.
pub(super) fn rule_target(groups: &[coppercraft_drc::LengthGroup], n: pcb::NetId) -> Result<Option<Coord>> {
    groups.iter().find_map(|g| goal_in(g, n).transpose()).transpose()
}

/// What net `n` of `pr` must reach under the rules in delay units: a length of its own.
fn timed_goal(groups: &[coppercraft_drc::LengthGroup], pr: &coppercraft_route::Pair, n: pcb::NetId) -> Result<Option<Coord>> {
    let timed = groups.iter().filter(|g| g.by_delay && g.pair.as_ref().is_none_or(|p| *p == pr.name));
    Ok(timed.filter_map(|g| goal_in(g, n).transpose()).collect::<Result<Vec<_>>>()?.into_iter().max())
}

/// The longest net of the group rules by length over either net of `pr`, 0 without one.
fn group_goal(groups: &[coppercraft_drc::LengthGroup], pr: &coppercraft_route::Pair) -> Result<Coord> {
    let by_length = groups.iter().filter(|g| !g.by_delay && g.pair.is_none());
    let goals = by_length.flat_map(|g| [pr.pos, pr.neg].map(|n| goal_in(g, n).transpose())).flatten();
    Ok(goals.collect::<Result<Vec<_>>>()?.into_iter().max().unwrap_or(0))
}

/// A pair's skew as the tuning commands report it.
fn pair_skew(b: &pcb::Board, pr: &coppercraft_route::Pair) -> Value {
    let mut out = json!(coppercraft_route::skew(b, pr));
    out["pair"] = json!(pr.name);
    out
}

cmd!(PCB_TUNE_LENGTH, "pcb.route.tune_length", "Interactive Length Tuning", "Lengthen a routed net with meanders (bumps to one side of its straight tracks) until it reaches a length, keeping the clearance rules. Bumps stay away from anything that joins a track part-way along (a branch, pad or via) and from the net's other copper; when that leaves too little room the error names the joint. Give a `pair` (\"D\") to bring its shorter net up to the longer one (both up to the longest of a MatchedLengths group over several pairs when there is one), or a `net` with a `target` length or a net to `match_to` (a net of a pair matches its partner by default). `amplitude` is how far a bump stands out, `spacing` the space between its legs; without both, their size is worked out to reach the target. Without a target, a net under a MatchedLengths rule is brought up to the longest net of that rule. Give an `item` (a track id) to put the bumps on that track only, from the point `from` towards `to` on it (both default to its ends) and to one `side` (\"left\" or \"right\" of its direction), as the app's tuning tool does; then the result may stop short of the target when the bumps do not fit. Give `from` and `to` on different tracks of one unbranched run (for example either side of a 45 degree bend) to make one editable pattern across the run instead: the tracks must be of the net on one layer and width and meet only at clean joints, with no pad, via or branch there, and refusals change nothing. The bumps are length tuning patterns, whose ids are in `patterns`: change one with pcb.tuning.set, take it off with pcb.tuning.delete. An `item` with a `pair` tunes both nets of the pair together on that track and the partner's track beside it, keeping the gap (Interactive Diff Pair Length Tuning); an `item` with `match_to` its partner evens the pair (skew tuning). `style` is \"accordion\" (bumps side by side), \"trombone\" (one wide U, as high as needed) or \"sawtooth\" (teeth). `corners` is \"rounded\" (the default: arcs, smaller ones where there is little room, then 45 degree lines), \"45\" (45 degree lines), \"mitered_arcs\", \"mitered_lines\" or \"square\"; `miter` is the size of cut corners in percent of the distance between legs (0 is square, 50 the most, default 50). Accordion and sawtooth bumps alternate sides when `single_side` is false and there is room (default true: one side only; a trombone is one wide U).", edits: true,
    example: json!({"board": 0, "pair": "D", "amplitude": "0.5mm", "spacing": "0.3mm", "style": "accordion", "corners": "rounded"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, net: Option<String>, pair: Option<String>, target: Option<Len>, match_to: Option<String>, amplitude: Option<Len>, spacing: Option<Len>, style: Option<String>, corners: Option<String>, miter: Option<f64>, single_side: Option<bool>, item: Option<u64>, from: Option<P>, to: Option<P>, side: Option<String> }
        let a: A = params("pcb.route.tune_length", v)?;
        let style = match a.style.as_deref() {
            None => coppercraft_route::Style::Accordion,
            Some(st) => coppercraft_route::Style::parse(st).ok_or_else(|| Error::Refused(format!("style {st} is not \"accordion\", \"trombone\" or \"sawtooth\"")))?,
        };
        let tuning_corners = match a.corners.as_deref() {
            None => TuningCorners::default(),
            Some(c) => super::tuning::corners(c)?,
        };
        let corners: coppercraft_route::Corners = tuning_corners.into();
        let miter = a.miter.unwrap_or(TuningCorners::MOST);
        if !(0.0..=TuningCorners::MOST).contains(&miter) {
            return Err(Error::Refused(format!("miter {miter} is not from 0 to 50 percent (0 is square, 50 the most)")));
        }
        let form = PatternOptions { single_side: a.single_side.unwrap_or(true), corners: tuning_corners, miter };
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let id = |x: &str| b.net(x).ok_or_else(|| Error::Refused(format!("no net {x} on the board (net names are case sensitive; update the PCB from the schematic)")));
        let len = |n: pcb::NetId| coppercraft_drc::net_length(b, n);
        let side = super::tuning::side(a.side.as_deref())?;
        let mut along = None;
        let mut item_net = None;
        if let Some(i) = a.item {
            let it = b.items.iter().find(|x| x.id.0 == i).ok_or_else(|| Error::Refused(format!("no item {i} on board {} (click a track of the net to tune)", a.board)))?;
            let (pcb::Kind::Track { a: ta, b: tb, .. }, Some(n)) = (&it.kind, it.net) else {
                return Err(Error::Refused(format!("item {i} is not a track on a net (tuning puts bumps in a straight track)")));
            };
            item_net = Some(n);
            along = Some(coppercraft_route::Along { track: Id(i), from: a.from.map_or(*ta, P::pt), to: a.to.map_or(*tb, P::pt), side });
        }
        let size = if a.amplitude.is_none() && a.spacing.is_none() { TuningSize::Auto } else { TuningSize::Manual };
        let opts = |target| coppercraft_route::TuneOptions { target, amplitude: a.amplitude.map(|x| x.0), spacing: a.spacing.map(|x| x.0), style, corners, along };
        let all = coppercraft_route::pairs(b);
        let groups = coppercraft_drc::length_groups(b);
        let group_target = |n: pcb::NetId| rule_target(&groups, n);
        let mut jobs: Vec<(pcb::NetId, Coord, TargetFrom)> = vec![];
        let pair;
        let net_arg = match (item_net, &a.net) {
            (Some(n), Some(name)) if id(name)? != n => return Err(Error::Refused(format!("item {} is on {}, not {name}", a.item.unwrap_or_default(), b.net_name(n).unwrap_or("?")))),
            (Some(n), _) => Some(b.net_name(n).unwrap_or("?").to_string()),
            (None, n) => n.clone(),
        };
        let pair_arg = if item_net.is_some() { None } else { a.pair.clone() };
        // A track and a pair: both nets together on that track and its partner beside it.
        let mut together = None;
        if let (Some(n), Some(q)) = (item_net, &a.pair) {
            let pr = pick_pair(b, Some(q), None, &PairAt::Part(String::new()), &PairAt::Part(String::new()))?;
            if n != pr.pos && n != pr.neg {
                return Err(Error::Refused(format!("item {} is on {}, not a net of pair {}", a.item.unwrap_or_default(), b.net_name(n).unwrap_or("?"), pr.name)));
            }
            let target = match a.target.as_ref() {
                Some(t) => (t.0, TargetFrom::Manual),
                None => (group_target(pr.pos)?.or(group_target(pr.neg)?).ok_or_else(|| Error::Refused(format!("give a `target` length for pair {} (or put its nets under a MatchedLengths rule with the nets to match)", pr.name)))?, TargetFrom::Rules),
            };
            together = Some((pr, target));
        }
        if let Some((pr, (target, from))) = together {
            let t = coppercraft_route::tune_pair_with(b, pr.pos, pr.neg, &opts(target), &form).map_err(Error::Refused)?;
            let done = apply_tuned(s, a.board, &t, &opts(target), &form, (from, size))?;
            return Ok(json!({"tuned": done, "pair": pair_skew(&s.project.boards[a.board], &pr)}));
        }
        match (&pair_arg, &net_arg) {
            (Some(q), _) => {
                let pr = pick_pair(b, Some(q), None, &PairAt::Part(String::new()), &PairAt::Part(String::new()))?;
                match a.target {
                    Some(t) => jobs.extend([(pr.pos, t.0, TargetFrom::Manual), (pr.neg, t.0, TargetFrom::Manual)].into_iter().filter(|(n, t, _)| len(*n) < *t)),
                    None => {
                        let (lp, ln) = (len(pr.pos), len(pr.neg));
                        if lp == 0 || ln == 0 {
                            return Err(Error::Refused(format!("route both nets of pair {} first (pcb.route.diff_pair)", pr.name)));
                        }
                        // Up to the longer of the two, or to the longest net of a group rule over
                        // several pairs (all USB ports matched) when that is longer still.
                        let group = group_goal(&groups, &pr)?;
                        for n in [pr.pos, pr.neg] {
                            let timed = timed_goal(&groups, &pr, n)?;
                            let goal = timed.unwrap_or(lp.max(ln)).max(group);
                            let from = if timed.is_some() || group > lp.max(ln) { TargetFrom::Rules } else { TargetFrom::Net };
                            jobs.extend((len(n) < goal).then_some((n, goal, from)));
                        }
                    }
                }
                pair = Some(pr);
            }
            (None, Some(n)) => {
                let net = id(n)?;
                let partner = all.iter().find(|p| p.pos == net || p.neg == net);
                pair = partner.cloned();
                let (target, from) = match (a.target, &a.match_to) {
                    (Some(t), _) => (t.0, TargetFrom::Manual),
                    (None, Some(m)) => (len(id(m)?), TargetFrom::Net),
                    (None, None) => match (group_target(net)?, partner) {
                        (Some(t), _) => (t, TargetFrom::Rules),
                        (None, Some(pr)) => (len(if pr.pos == net { pr.neg } else { pr.pos }), TargetFrom::Net),
                        (None, None) => return Err(Error::Refused(format!("give a `target` length or a net to `match_to` for {n} (or put it under a MatchedLengths rule)"))),
                    },
                };
                jobs.push((net, target, from));
            }
            (None, None) => return Err(Error::Refused("give the `net` (with `target` or `match_to`) or the `pair` to tune".into())),
        }
        let mut done = vec![];
        for (net, target, from) in jobs {
            if a.item.is_some() && a.from.is_some() && a.to.is_some() && a.pair.is_none() {
                let o = opts(target);
                if let Some(v) = apply_run(s, a.board, net, &o, &form, (from, size))? {
                    done.push(v);
                    continue;
                }
            }
            let b = &s.project.boards[a.board];
            let (t, used) = if size == TuningSize::Auto { coppercraft_route::tune_fitted_with(b, net, &opts(target), &form) } else { coppercraft_route::tune_length_with(b, net, &opts(target), &form).map(|t| (t, opts(target))) }.map_err(Error::Refused)?;
            done.extend(apply_tuned(s, a.board, &[t], &used, &form, (from, size))?);
        }
        let b = &s.project.boards[a.board];
        let matched = pair.map(|pr| pair_skew(b, &pr));
        Ok(json!({"tuned": done, "pair": matched}))
    });
