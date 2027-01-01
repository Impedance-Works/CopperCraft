//! Polygon pours: add, edit, repour and remove. An edit near a pour leaves its fill alone, except
//! as `Session::refill_pours` says. `pcb.drc` lists pours whose fill no longer matches the copper
//! around them.

use super::board::{LayerArg, copper_layer};
use super::{Len, P, board_mut};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::{Id, Project, Shared, pcb};
use coppercraft_pour::{Connect, Settings};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::LazyCell;
use std::collections::HashMap;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_POUR_ADD, &PCB_POUR_REPOUR, &PCB_POUR_SET, &PCB_POUR_REMOVE]
}

/// Pour settings, saved with the pour; anything never set follows the board's rules
/// (Clearance, PolygonConnect). `clearance` can only widen what the Clearance rules ask.
#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct SettingsArg {
    clearance: Option<Len>,
    edge_clearance: Option<Len>,
    /// "relief" (thermal spokes), "relief45" (spokes at 45 degrees), "direct", "none" or "rule" for the board's rule.
    connect: Option<String>,
    spokes: Option<u8>,
    spoke_width: Option<Len>,
    air_gap: Option<Len>,
    min_width: Option<Len>,
    /// Pieces of copper smaller than this are left out, joined to the net or not; 0 keeps them all.
    min_island_mm2: Option<f64>,
    remove_islands: Option<bool>,
}

/// The pour's stored settings with `a` applied. Relief values left out keep the pour's or the
/// board's current ones.
fn apply(b: &pcb::Board, cur: &pcb::PourSettings, a: &SettingsArg) -> Result<pcb::PourSettings> {
    let mut o = *cur;
    o.clearance = a.clearance.map(|l| l.0).or(o.clearance);
    o.edge_clearance = a.edge_clearance.map(|l| l.0).or(o.edge_clearance);
    o.min_width = a.min_width.map(|l| l.0).or(o.min_width);
    if let Some(a) = a.min_island_mm2 {
        if !(0.0..=1e6).contains(&a) {
            return Err(Error::Refused(format!("min_island_mm2 {a} is not an area a piece of copper can have: give square millimetres, such as 1.6, or 0 to keep every piece")));
        }
        o.min_island = (a > 0.0).then_some((a * 1e12).round() as i64);
    }
    let base = Settings::from_board(b).with_pour(cur);
    let (spokes, angle, width, gap) = match base.pads {
        Connect::Relief { spokes, angle, conductor_width, air_gap } => (spokes, angle, conductor_width, air_gap),
        _ => (4, 0.0, coppercraft_model::geom::mil(10.0), coppercraft_model::geom::mil(10.0)),
    };
    let relief = |angle: f64| pcb::PourConnect::Relief { spokes: a.spokes.unwrap_or(spokes), angle, width: a.spoke_width.map_or(width, |l| l.0), air_gap: a.air_gap.map_or(gap, |l| l.0) };
    let tweaks = a.spokes.is_some() || a.spoke_width.is_some() || a.air_gap.is_some();
    match a.connect.as_deref().map(str::to_ascii_lowercase).as_deref() {
        None if tweaks => o.pads = Some(relief(angle)),
        None => {}
        Some("relief") => o.pads = Some(relief(0.0)),
        Some("relief45") => o.pads = Some(relief(45.0)),
        Some("direct") => o.pads = Some(pcb::PourConnect::Direct),
        Some("none") => o.pads = Some(pcb::PourConnect::None),
        Some("rule") => o.pads = None,
        Some(x) => return Err(Error::Refused(format!("connect `{x}` is not a style (use \"relief\", \"relief45\", \"direct\", \"none\", or \"rule\" for the board's rule)"))),
    }
    Ok(o)
}

/// Fill one pour and describe the result.
fn fill(b: &mut pcb::Board, id: Id) -> Result<Value> {
    touch(b, vec![id], true)?;
    Ok(summaries(b, &[id]).remove(0))
}

/// What a command's change did to the pours: which were repoured, which it left out of date,
/// and which lost more than half their copper.
#[derive(Default)]
pub(super) struct Touched {
    pub repoured: Vec<u64>,
    pub stale: Vec<u64>,
    pub shrunk: Vec<Value>,
}

/// Refill the pours `ids`, which a command's own change put out of date, when `refill`
/// (`Session::refill_pours`) says so; else leave their fills to the user.
pub(super) fn touch(b: &mut pcb::Board, ids: Vec<Id>, refill: bool) -> Result<Touched> {
    let said = ids.iter().map(|i| i.0).collect();
    if !refill {
        return Ok(Touched { stale: said, ..Default::default() });
    }
    let before = areas(b);
    let set = Settings::from_board(b);
    coppercraft_pour::repour_many(b, &ids, &set).map_err(|e| Error::Refused(format!("could not repour the pours this changes: {e}")))?;
    Ok(Touched { repoured: said, shrunk: shrunk_pours(b, &ids, &before), ..Default::default() })
}

/// Refill the pours `ids`, those the change from `was` put out of date, and any later pours a refill
/// puts out of date in turn. One that stays out of date however often it is filled is named so.
fn refill_since(b: &mut pcb::Board, was: &pcb::Board, ids: Vec<Id>) -> Result<Touched> {
    let before = areas(b);
    let mut done = ids.clone();
    let mut next = ids;
    next.extend(coppercraft_pour::stale_since(b, was));
    // Each round settles at least one more pour of a layer, so more rounds than pours gain nothing.
    for _ in 0..=before.len() {
        next.sort_unstable();
        next.dedup();
        touch(b, next.clone(), true)?;
        done.extend(&next);
        let more = coppercraft_pour::stale_since(b, was);
        if more.is_empty() || more == next {
            next = more;
            break;
        }
        next = more;
    }
    done.sort_unstable();
    done.dedup();
    let shrunk = shrunk_pours(b, &done, &before);
    Ok(Touched { repoured: done.iter().map(|i| i.0).collect(), stale: next.iter().map(|i| i.0).collect(), shrunk })
}

/// After an edit, the internal planes whose splits it changed follow them, as in Altium, also
/// where the fills wait for the user: those pours leave the `stale_pours` of the `result`.
pub(super) fn after_edit(before: &Project, after: &mut Project, result: &mut Value) {
    for b in &mut after.boards {
        let Some(old) = before.boards.iter().find(|o| o.id == b.id && !Shared::same(o, b)) else { continue };
        // Cancelled, or a pour that cannot be filled: they stay out of date, and are named so.
        let Ok(done) = coppercraft_pour::resplit(b, old) else { continue };
        if let Some(stale) = result.get_mut("stale_pours").and_then(Value::as_array_mut) {
            stale.retain(|id| !done.iter().any(|d| id.as_u64() == Some(d.0)));
        }
    }
}

/// The filled area of each pour, in square nanometres.
fn areas(b: &pcb::Board) -> HashMap<Id, f64> {
    b.items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pour(p) => Some((i.id, fill_nm2(p))),
        _ => None,
    }).collect()
}

/// The filled area of `p`, in square nanometres.
fn fill_nm2(p: &pcb::Pour) -> f64 {
    p.fill.iter().map(|g| g.area()).sum()
}

/// The filled area of `p` in square millimetres, to three decimals.
pub(super) fn area_mm2(p: &pcb::Pour) -> f64 {
    // `+ 0.0` turns the -0.0 of an empty fill into 0.
    (fill_nm2(p) / 1e9).round() / 1000.0 + 0.0
}

/// `nm2` square nanometres in square millimetres, to two decimals.
fn mm2_two(nm2: f64) -> f64 {
    // `+ 0.0` turns the -0.0 of an empty fill into 0.
    (nm2 / 1e10).round() / 100.0 + 0.0
}

/// The pours `ids` left with less than half their copper in a refill, with both areas.
fn shrunk_pours(b: &pcb::Board, ids: &[Id], before: &HashMap<Id, f64>) -> Vec<Value> {
    ids.iter().filter_map(|id| {
        let pcb::Kind::Pour(p) = &b.items.iter().find(|i| i.id == *id)?.kind else { return None };
        let was = before.get(id).copied().unwrap_or(0.0);
        let now = fill_nm2(p);
        (was > 0.0 && now * 2.0 < was).then(|| json!({
            "id": id.0,
            "name": p.name,
            "net": p.net.and_then(|n| b.net_name(n)),
            "layer": super::pour_manage::layer_arg(b, p.layer),
            "before_mm2": mm2_two(was),
            "after_mm2": mm2_two(now),
        }))
    }).collect()
}

/// What to say of each of the pours `ids`. Which pours are blocked is a check of the whole board,
/// made once for all of them, and only if one of them asks.
fn summaries(b: &pcb::Board, ids: &[Id]) -> Vec<Value> {
    let blocked = Blocked::new(Box::new(|| find_blocked(b)));
    ids.iter().map(|id| summary(b, *id, &blocked)).collect()
}

/// `out` with the `pours` just filled, and in `warnings` why any of them came out empty.
fn with_warnings(mut out: Value, pours: &[Value]) -> Value {
    let warnings: Vec<Value> = pours.iter().filter_map(|p| p.get("warning").cloned()).collect();
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    out["pours"] = json!(pours);
    out
}

fn find_blocked(b: &pcb::Board) -> Vec<coppercraft_pour::Blocked> {
    #[cfg(test)]
    tests::SEARCHES.with(|n| n.set(n.get() + 1));
    coppercraft_pour::blocked(b)
}

/// [`coppercraft_pour::blocked`], worked out when it is first needed.
type Blocked<'a> = LazyCell<Vec<coppercraft_pour::Blocked>, Box<dyn FnOnce() -> Vec<coppercraft_pour::Blocked> + 'a>>;

fn summary(b: &pcb::Board, id: Id, blocked: &Blocked) -> Value {
    let Some(pcb::Kind::Pour(p)) = b.items.iter().find(|i| i.id == id).map(|i| &i.kind) else { return json!({"id": id.0}) };
    let mut v = json!({"id": id.0, "name": p.name, "area_mm2": area_mm2(p), "islands": p.fill.len()});
    if p.fill.is_empty() {
        v["warning"] = json!(empty_reason(b, id, p, blocked));
    } else if area_mm2(p) * 1e13 < coppercraft_model::geom::ring_area(&p.outline).abs() && let Some(why) = blocked_reason(b, id, p, blocked) {
        // Only dots over the pads and vias of its own net.
        v["warning"] = json!(why);
    }
    v
}

/// The name of pour `id`, or its net, layer and id when it has none, as a KiCad zone.
fn called(b: &pcb::Board, id: Id, p: &pcb::Pour) -> String {
    if !p.name.is_empty() {
        let extra = b.items.iter().chain(&b.shelved).find(|i| i.id == id).map_or_else(String::new, |it| coppercraft_pour::same_name_extra(b, it, p));
        return format!("{}{extra}", p.name);
    }
    format!("{} ({} on {})", id.0, p.net.and_then(|n| b.net_name(n)).unwrap_or("no net"), super::nettools::layer_label(b, p.layer))
}

/// Why pour `id` can never fill where it is in the pour order, if it cannot.
fn blocked_reason(b: &pcb::Board, id: Id, p: &pcb::Pour, blocked: &Blocked) -> Option<String> {
    let x = blocked.iter().find(|x| x.id == id)?;
    Some(format!("pour {} will never pour: {} above it in the pour order covers all of it. Move it up with pcb.pour.unblock, then repour", called(b, id, p), super::pour_manage::labels(b, &x.by)))
}

/// Names of same-net pours on the layer, poured after `p`, whose fill would join `would`.
fn later_same_net(b: &pcb::Board, id: Id, p: &pcb::Pour, would: &[coppercraft_model::geom::Polygon]) -> Vec<String> {
    let order = coppercraft_pour::pour_ids(b);
    let at = order.iter().position(|i| *i == id);
    let net = p.net.or_else(|| b.items.iter().find(|i| i.id == id).and_then(|i| i.net));
    b.items.iter().filter_map(|i| {
        let pcb::Kind::Pour(q) = &i.kind else { return None };
        let after = at.zip(order.iter().position(|x| *x == i.id)).is_some_and(|(a, j)| j > a);
        (i.id != id && after && q.layer == p.layer && q.net.or(i.net) == net && !q.fill.is_empty() && coppercraft_pour::fills_join(would, q.fill.as_slice()))
            .then(|| called(b, i.id, q))
    }).collect()
}

/// Why pour `id` came out empty: islands all removed for want of copper on its net, or no room at all.
fn empty_reason(b: &pcb::Board, id: Id, p: &pcb::Pour, blocked: &Blocked) -> String {
    if coppercraft_model::geom::on_one_line(&p.outline) {
        return format!("pour {} is empty: its outline encloses no area, so nothing can fill it. Delete it, or give it an outline with pcb.pour.set `points`", called(b, id, p));
    }
    if let Some(why) = blocked_reason(b, id, p, blocked) {
        return why;
    }
    let net = p.net.and_then(|n| b.nets.get(n.0 as usize)).map(|n| n.name.as_str());
    if net.is_none() && p.remove_islands && p.settings.remove_dead {
        return format!("pour {} is empty: it is on no net and removes dead copper, which is all it could have. Give it a net, or set remove_islands false to fill it", called(b, id, p));
    }
    if let (Some(net), true) = (net, p.remove_islands) {
        let mut keep = b.clone();
        if let Some(pcb::Kind::Pour(q)) = keep.items.iter_mut().find(|i| i.id == id).map(|i| &mut i.kind) {
            q.remove_islands = false;
        }
        let st = Settings::from_board(&keep);
        let kept = coppercraft_pour::repour(&mut keep, id, &st).is_ok()
            && keep.items.iter().any(|i| i.id == id && matches!(&i.kind, pcb::Kind::Pour(q) if !q.fill.is_empty()));
        if kept {
            let would: &[coppercraft_model::geom::Polygon] = keep.items.iter().find_map(|i| match &i.kind {
                pcb::Kind::Pour(q) if i.id == id => Some(q.fill.as_slice()),
                _ => None,
            }).unwrap_or(&[]);
            let later = later_same_net(b, id, p, would);
            if !later.is_empty() {
                let (them, it, comes) = if later.len() == 1 { (format!("pour {}", later[0]), "it", "comes") } else { (format!("pours {}", later.join(", ")), "them", "come") };
                return format!("pour {} on {net}: no {net} copper inside, every island removed. {them} on this layer {comes} later in the pour order: move this pour below {it} in the pour order with pcb.pour.reorder, then repour; or place or route {net} copper inside the outline, pick another net, or set remove_islands false to keep the islands", called(b, id, p));
            }
            return format!("pour {} on {net}: no {net} copper inside, every island removed. Place or route {net} copper inside the outline and repour, pick another net, or set remove_islands false to keep the islands", called(b, id, p));
        }
    }
    format!("pour {} came out empty: its outline is outside the board, or other nets' copper and keepouts cover all of it", called(b, id, p))
}

/// The board's net `name`. A pour that removes islands never makes a net: with no copper on it,
/// every island goes and nothing is poured. One that keeps its islands may start a new net (a plane).
fn pour_net(b: &mut pcb::Board, name: Option<String>, islands: bool) -> Result<Option<pcb::NetId>> {
    let Some(name) = name else { return Ok(None) };
    if let Some(n) = b.net(&name) {
        return Ok(Some(n));
    }
    if !islands {
        b.nets.push(pcb::Net { name });
        return Ok(Some(pcb::NetId(b.nets.len() as u32 - 1)));
    }
    let mut nets: Vec<&str> = b.nets.iter().map(|n| n.name.as_str()).filter(|n| !n.is_empty()).collect();
    nets.sort_unstable();
    let list = if nets.is_empty() { "it has no nets yet".to_string() } else { format!("its nets are {}", nets.join(", ")) };
    Err(Error::Refused(format!("no net {name} on the board ({list}): a pour only joins copper already on its net. Pick one of those, place {name} copper first, set remove_islands false to pour it as a plane, or leave out net for a No Net pour")))
}

pub(super) fn pour_mut(b: &mut pcb::Board, id: u64) -> Result<&mut pcb::Pour> {
    match b.items.iter_mut().find(|i| i.id == Id(id)).map(|i| &mut i.kind) {
        Some(pcb::Kind::Pour(p)) => Ok(p),
        Some(_) => Err(Error::Refused(format!("item {id} is not a pour"))),
        None => Err(Error::Refused(format!("no pour {id} on the board (pcb.pour.repour with no id lists them)"))),
    }
}

fn outline(points: Vec<P>) -> Result<Vec<coppercraft_model::geom::Point>> {
    if points.len() < 3 {
        return Err(Error::Refused("a pour outline needs at least three points".into()));
    }
    Ok(points.into_iter().map(P::pt).collect())
}

/// A name for a new pour: `Polygon N` with `N` one above every such name in use on `b`, so two
/// pours never share a name after one is deleted.
pub(super) fn new_name(b: &pcb::Board) -> String {
    let used = b.items.iter().chain(&b.shelved).filter_map(|i| match &i.kind {
        pcb::Kind::Pour(p) => p.name.strip_prefix("Polygon ")?.parse::<u64>().ok(),
        _ => None,
    });
    format!("Polygon {}", used.max().map_or(1, |n| n + 1))
}

/// Another pour on `b` (shelved ones too) already called `name`, apart from `except`.
fn taken_name(b: &pcb::Board, name: &str, except: &[Id]) -> Option<Id> {
    b.items.iter().chain(&b.shelved).find_map(|i| match &i.kind {
        pcb::Kind::Pour(p) if p.name == name && !except.contains(&i.id) => Some(i.id),
        _ => None,
    })
}

/// A name for a pour copied, split or exploded onto `b`: its own when that name is free there,
/// else the next `Polygon N` above those in use.
pub(super) fn free_name(b: &pcb::Board, wanted: &str) -> String {
    if taken_name(b, wanted, &[]).is_none() { wanted.to_string() } else { new_name(b) }
}

/// The refusal for a name another pour already has, naming it and the fix.
fn name_taken(b: &pcb::Board, name: &str, other: Id) -> Error {
    let (layer, net) = b.items.iter().chain(&b.shelved).find(|i| i.id == other).and_then(|i| match &i.kind {
        pcb::Kind::Pour(p) => Some((p.layer.title(b.stack.copper_count().max(2)), p.net.or(i.net).and_then(|n| b.net_name(n)).unwrap_or("no net").to_string())),
        _ => None,
    }).unwrap_or_else(|| ("unknown layer".into(), "no net".into()));
    Error::Refused(format!("a pour is already called {name:?} (id {}, {layer}, {net}): choose another name, or rename that one first with pcb.pour.set (id {})", other.0, other.0))
}

fn name_of(b: &pcb::Board, id: Id) -> Option<&str> {
    b.items.iter().find(|i| i.id == id).and_then(|i| match &i.kind {
        pcb::Kind::Pour(p) => Some(p.name.as_str()),
        _ => None,
    })
}

cmd!(PCB_POUR_ADD, "pcb.pour.add", "Polygon Pour", "Add a copper pour (a filled area, usually a ground plane) on net `net` inside the outline `points`, and fill it at once. Copper of other nets is kept clear by the Clearance rule for the pour (`InPolygon`) and each object, or by `settings.clearance` where that is wider; pads of the net join with thermal spokes unless `settings.connect` is \"direct\". A pour joins the finished fill of a pour of its own net on its layer that is poured before it in the pour order, where the two fills overlap or touch. It is poured before every other pour and takes the copper where they overlap, except that one drawn round other pours goes just below those, and one that joins a filled pour of its net, with no other net's pour there, just below that; `order` (lower pours first) puts it at that place, before a pour that has it already, which moves down. Its name is `name` when given, else the next `Polygon N` above those in use (shelved pours count). A given name another pour already has is refused. No other pour is repoured: `stale_pours` lists those to repour with pcb.pour.repour. Returns the filled area and the number of separate copper islands.", edits: true,
    example: json!({"board": 0, "net": "GND", "layer": "bottom", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"], [0, "15mm"]], "settings": {"clearance": "0.3mm", "connect": "relief", "spoke_width": "0.3mm", "remove_islands": true}}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, net: Option<String>, layer: LayerArg, points: Vec<P>, name: Option<String>, order: Option<u32>, #[serde(default)] settings: SettingsArg }
        let a: A = params("pcb.pour.add", v)?;
        let id = s.project.new_id();
        let b = board_mut(s, a.board)?;
        let layer = copper_layer(b, &a.layer)?;
        let settings = apply(b, &pcb::PourSettings::default(), &a.settings)?;
        let name = match a.name {
            Some(name) => {
                if let Some(other) = taken_name(b, &name, &[]) {
                    return Err(name_taken(b, &name, other));
                }
                name
            }
            None => new_name(b),
        };
        let net = pour_net(b, a.net, a.settings.remove_islands.unwrap_or(true))?;
        let pour = pcb::Pour { name, layer, outline: outline(a.points)?, net, order: a.order.unwrap_or(0), remove_islands: a.settings.remove_islands.unwrap_or(true), settings, fill: Default::default(), poured: 0 };
        b.items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Pour(pour) }.into());
        match a.order {
            Some(n) => coppercraft_pour::place_at(b, id, n),
            None => coppercraft_pour::place(b, id),
        }
        let mut said = fill(b, id)?;
        said["stale_pours"] = json!(coppercraft_pour::stale(b).iter().map(|i| i.0).collect::<Vec<_>>());
        Ok(said)
    });

cmd!(PCB_POUR_REPOUR, "pcb.pour.repour", "Repour", "Recompute the fill of pour `id`, of the pours in `ids` (in pour order), or of every pour on the board (in pour order) when both are left out. Run it after moving or routing copper near a pour; pcb.drc lists stale pours. `warnings` names each pour that came out empty, and why. `shrunk` lists every pour left with less than half the copper it had, empty or not, with its `before_mm2` and `after_mm2`.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, id: Option<u64>, ids: Option<Vec<u64>> }
        let a: A = params("pcb.pour.repour", v)?;
        let b = board_mut(s, a.board)?;
        let ids = match a.id {
            None if a.ids.is_some() => {
                let want = a.ids.unwrap_or_default();
                for id in &want {
                    pour_mut(b, *id)?;
                }
                coppercraft_pour::pour_ids(b).into_iter().filter(|i| want.contains(&i.0)).collect()
            }
            Some(id) => {
                pour_mut(b, id)?;
                vec![Id(id)]
            }
            None => coppercraft_pour::pour_ids(b),
        };
        let order = ids.clone();
        let done = touch(b, ids, true)?;
        let pours = summaries(b, &order);
        let mut out = with_warnings(json!({}), &pours);
        if !done.shrunk.is_empty() {
            out["shrunk"] = json!(done.shrunk);
        }
        Ok(out)
    });

cmd!(PCB_POUR_SET, "pcb.pour.set", "Pour Properties", "Change pour `id`, or several with `ids` (all but `points`): its `name`, `net`, `layer`, outline `points`, `order` (lower pours first), `remove_islands` or `settings` (saved with the pour), and refill it. A `name` another pour already has (shelved ones count) is refused, and so is one name for several pours that it would change. In the app the fill waits for a repour, and `stale_pours` names the pour. A new `order` never refills anything: `stale_pours` lists the pours it put out of date, for pcb.pour.repour. When it refills, `shrunk` lists every pour left with less than half the copper it had, empty or not, with its `before_mm2` and `after_mm2`.", edits: true,
    example: json!({"board": 0, "id": 50, "net": "GND", "remove_islands": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, id: Option<u64>, #[serde(default)] ids: Vec<u64>, name: Option<String>, net: Option<String>, layer: Option<LayerArg>, points: Option<Vec<P>>, order: Option<u32>, remove_islands: Option<bool>, #[serde(default)] settings: SettingsArg }
        let a: A = params("pcb.pour.set", v)?;
        let refill = s.refill_pours && a.order.is_none();
        let b = board_mut(s, a.board)?;
        let ids = match (a.id, a.ids) {
            (Some(id), ids) if ids.is_empty() => vec![id],
            (None, ids) if !ids.is_empty() && a.points.is_none() => ids,
            _ => return Err(Error::Refused("give `id` for one pour, or `ids` for several (which cannot share `points`)".into())),
        };
        let layer = a.layer.as_ref().map(|l| copper_layer(b, l)).transpose()?;
        let outline = a.points.map(outline).transpose()?;
        for id in &ids {
            pour_mut(b, *id)?;
        }
        if let Some(name) = &a.name {
            if ids.len() > 1 {
                if ids.iter().any(|id| name_of(b, Id(*id)).is_some_and(|old| old != name.as_str())) {
                    return Err(Error::Refused(format!("one name for several pours would give them all the name {name:?}: rename them one at a time, or leave `name` out")));
                }
            } else if let Some(id) = ids.first().copied()
                && name_of(b, Id(id)).is_some_and(|old| old != name.as_str())
                && let Some(other) = taken_name(b, name, &[Id(id)])
            {
                return Err(name_taken(b, name, other));
            }
        }
        let was = if refill { Some(b.clone()) } else { None };
        if let Some(n) = a.order {
            coppercraft_pour::set_orders(b, &ids.iter().map(|i| (Id(*i), n)).collect::<Vec<_>>());
        }
        for id in &ids {
            let islands = a.remove_islands.or(a.settings.remove_islands).unwrap_or(pour_mut(b, *id)?.remove_islands);
            let net = match &a.net { Some(n) => Some(pour_net(b, Some(n.clone()), islands)?), None => None };
            let cur = pour_mut(b, *id)?.settings;
            let settings = apply(b, &cur, &a.settings)?;
            let item = b.items.iter_mut().find(|i| i.id == Id(*id)).ok_or_else(|| Error::Refused(format!("no pour {id}")))?;
            if let Some(n) = net {
                item.net = n;
            }
            let pcb::Kind::Pour(p) = &mut item.kind else { unreachable!() };
            p.net = net.unwrap_or(p.net);
            if let Some(name) = &a.name {
                p.name.clone_from(name);
            }
            if let Some(o) = &outline {
                p.outline.clone_from(o);
            }
            p.layer = layer.unwrap_or(p.layer);
            (p.remove_islands, p.settings) = (islands, settings);
        }
        let done = if let Some(was) = &was {
            refill_since(b, was, ids.iter().map(|i| Id(*i)).collect())?
        } else {
            touch(b, coppercraft_pour::stale(b), false)?
        };
        let mut pours = summaries(b, &ids.iter().map(|i| Id(*i)).collect::<Vec<_>>());
        let mut said = if ids.len() == 1 { pours.remove(0) } else { json!({"pours": pours}) };
        said["stale_pours"] = json!(done.stale);
        if !done.shrunk.is_empty() {
            said["shrunk"] = json!(done.shrunk);
        }
        Ok(said)
    });

cmd!(PCB_POUR_REMOVE, "pcb.pour.remove", "Remove Pour", "Delete pour `id` and its fill.", edits: true,
    example: json!({"board": 0, "id": 50}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, id: u64 }
        let a: A = params("pcb.pour.remove", v)?;
        let b = board_mut(s, a.board)?;
        pour_mut(b, a.id)?;
        b.items.retain(|i| i.id != Id(a.id));
        Ok(json!({"removed": a.id}))
    });

/// Ids of pours whose fill is out of date, for pcb.drc.
pub(crate) fn stale(s: &Session, board: usize) -> Vec<u64> {
    s.project.boards.get(board).map(|b| coppercraft_pour::stale(b).into_iter().map(|i| i.0).collect()).unwrap_or_default()
}

/// What a check of board `bi` must say when pours are out of date, `own` of them the board's and the
/// rest on the boards its panel arrays embed: their old copper still counts as a connection.
pub(crate) fn stale_note(project: &coppercraft_model::Project, bi: usize, own: usize) -> Option<String> {
    let children: std::collections::BTreeSet<usize> = project.boards.get(bi).into_iter().flat_map(|b| &b.arrays).filter_map(|a| coppercraft_model::panel::child(project, a).ok()).map(|(i, _)| i).filter(|i| *i != bi).collect();
    let n = own + children.iter().filter_map(|&i| project.boards.get(i)).map(|b| coppercraft_pour::stale(b).len()).sum::<usize>();
    let (what, them) = if n == 1 { ("1 pour is".into(), "it") } else { (format!("{n} pours are"), "them") };
    (n > 0).then(|| format!("{what} out of date: connections through {them} are not checked until Repour (T,G,A or pcb.pour.repour)"))
}

/// Board `bi` flattened for checks ([`coppercraft_model::panel::flatten`]), with each panel copy of a pour
/// taken as current while its source pour on the embedded board is: a copy goes stale only with
/// its source.
pub(crate) fn flat_for_checks(project: &coppercraft_model::Project, bi: usize) -> std::result::Result<pcb::Board, String> {
    let mut flat = coppercraft_model::panel::flatten(project, bi)?;
    let Some(panel) = project.boards.get(bi) else { return Ok(flat) };
    let mut k = panel.items.len();
    let mut fresh = vec![];
    for a in &panel.arrays {
        let (_, child) = coppercraft_model::panel::child(project, a)?;
        let stale = coppercraft_pour::stale(child);
        for _ in coppercraft_model::panel::copies(a) {
            for (src, copy) in child.items.iter().zip(&flat.items[k.min(flat.items.len())..]) {
                if matches!(src.kind, pcb::Kind::Pour(_)) && !stale.contains(&src.id) {
                    fresh.push(copy.id);
                }
            }
            k += child.items.len();
        }
    }
    if !fresh.is_empty() {
        coppercraft_pour::restamp(&mut flat, &fresh);
    }
    Ok(flat)
}

/// pcb.drc's warning for each stale pour, shaped like a coppercraft-drc violation, at the pour's first corner.
pub(crate) fn stale_violations(s: &Session, board: usize, stale: &[u64]) -> Vec<Value> {
    let Some(b) = s.project.boards.get(board) else { return vec![] };
    stale.iter().filter_map(|&id| {
        let it = b.items.iter().find(|i| i.id == Id(id))?;
        let pcb::Kind::Pour(p) = &it.kind else { return None };
        let at = p.outline.first().copied().unwrap_or_default();
        Some(json!({
            "kind": "pour_out_of_date",
            "severity": "warning",
            "message": format!("pour {}{extra} out of date (T,G,A or repour)", p.name, extra = coppercraft_pour::same_name_extra(b, it, p)),
            "at": at,
            "items": [{"item": id}],
            "objects": [coppercraft_drc::names::describe(b, &coppercraft_drc::ItemRef::Item(Id(id)))],
        }))
    }).collect()
}

#[cfg(test)]
#[path = "pour_naming_tests.rs"]
mod naming_tests;

#[cfg(test)]
mod tests {
    use coppercraft_model::{Id, pcb};
    use crate::Session;
    use serde_json::{Value, json};

    thread_local! {
        /// How often a report on this thread looked for blocked pours.
        pub(super) static SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The search covers the whole board: made again for each pour, AFC v3 never finished (#1080).
    #[test]
    fn a_repour_looks_for_blocked_pours_once() {
        let mut s = led();
        for x in [500, 520, 540] {
            let at = |dx: u32, y: u32| json!([format!("{}mm", x + dx), format!("{y}mm")]);
            s.run("pcb.pour.add", json!({"layer": "top", "points": [at(0, 500), at(10, 500), at(10, 510), at(0, 510)]})).unwrap();
        }
        SEARCHES.set(0);
        let r = s.run("pcb.pour.repour", json!({})).unwrap();
        let asked = r["pours"].as_array().unwrap().iter().filter(|p| p["warning"].is_string()).count();
        assert!(asked >= 3, "each empty pour asks why: {r}");
        assert_eq!(SEARCHES.get(), 1);
    }

    fn led() -> Session {
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s
    }

    #[test]
    fn a_pour_never_makes_a_net_it_cannot_fill_and_says_why_it_is_empty() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        let area = json!([["2mm", "2mm"], ["20mm", "2mm"], ["20mm", "20mm"], ["2mm", "20mm"]]);
        // No GND on the board: refused, and no net appears.
        let e = s.run("pcb.pour.add", json!({"net": "GND", "layer": "top", "points": area})).unwrap_err().to_string();
        assert!(e.contains("no net GND on the board") && e.contains("No Net"), "{e}");
        assert!(s.project.boards[0].nets.iter().all(|n| n.name != "GND"));
        // GND exists but none of its copper is inside: every island goes, and the warning says so.
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["30mm", "25mm"], ["38mm", "25mm"]], "width": "0.3mm", "net": "GND"})).unwrap();
        let r = s.run("pcb.pour.add", json!({"net": "GND", "layer": "top", "points": area})).unwrap();
        assert_eq!((r["islands"].as_u64(), r["area_mm2"].to_string().as_str()), (Some(0), "0.0"), "{r}");
        assert!(r["warning"].as_str().unwrap().contains("no GND copper inside, every island removed"), "{r}");
        // A No Net pour keeps its copper.
        let r = s.run("pcb.pour.add", json!({"layer": "bottom", "points": area})).unwrap();
        assert!(r["area_mm2"].as_f64().unwrap() > 250.0 && r.get("warning").is_none(), "{r}");
    }

    #[test]
    fn a_pour_beside_one_of_its_net_says_when_pour_order_keeps_it_empty() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["4mm", "10mm"], ["6mm", "10mm"]], "width": "0.3mm", "net": "SYS"})).unwrap();
        let area = |x0: u32, x1: u32| json!([[format!("{x0}mm"), "2mm"], [format!("{x1}mm"), "2mm"], [format!("{x1}mm"), "20mm"], [format!("{x0}mm"), "20mm"]]);
        let r = s.run("pcb.pour.add", json!({"board": 0, "net": "SYS", "layer": "top", "points": area(2, 20)})).unwrap();
        assert!(r["area_mm2"].as_f64().unwrap() > 100.0, "{r}");
        let first = r["id"].as_u64().unwrap();
        let r = s.run("pcb.pour.add", json!({"board": 0, "net": "SYS", "layer": "top", "points": area(10, 30)})).unwrap();
        assert!(r["area_mm2"].as_f64().unwrap() > 100.0 && r.get("warning").is_none(), "a new pour fills after the one it joins: {r}");
        s.run("edit.undo", json!({})).unwrap();
        let r = s.run("pcb.pour.add", json!({"board": 0, "net": "SYS", "layer": "top", "order": 0, "points": area(10, 30)})).unwrap();
        let second = r["id"].as_u64().unwrap();
        assert_eq!(r["islands"], 0, "{r}");
        let warning = r["warning"].as_str().unwrap();
        assert!(warning.contains("Polygon 1") && warning.contains("later in the pour order") && warning.contains("pcb.pour.reorder"), "{warning}");
        let r = s.run("pcb.pour.reorder", json!({"board": 0, "ids": [first, second]})).unwrap();
        assert!(r.get("notes").is_none(), "{r}");
        let r = s.run("pcb.pour.repour", json!({"board": 0, "id": second})).unwrap();
        assert!(r["pours"][0]["area_mm2"].as_f64().unwrap() > 100.0 && r["pours"][0].get("warning").is_none(), "{r}");
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert_eq!(drc["stale_pours"], json!([]), "{drc}");
    }

    #[test]
    fn several_pours_take_one_change() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        let area = json!([["2mm", "2mm"], ["20mm", "2mm"], ["20mm", "20mm"], ["2mm", "20mm"]]);
        let ids: Vec<_> = ["top", "bottom"].map(|l| s.run("pcb.pour.add", json!({"layer": l, "points": area})).unwrap()["id"].clone()).into();
        let r = s.run("pcb.pour.set", json!({"ids": ids, "remove_islands": false, "settings": {"connect": "direct"}})).unwrap();
        assert_eq!(r["pours"].as_array().unwrap().len(), 2, "{r}");
        for i in &s.project.boards[0].items {
            let coppercraft_model::pcb::Kind::Pour(p) = &i.kind else { continue };
            assert!(!p.remove_islands && p.settings.pads == Some(coppercraft_model::pcb::PourConnect::Direct));
        }
        s.run("pcb.pour.set", json!({"ids": ids, "settings": {"connect": "rule"}})).unwrap();
        assert!(s.project.boards[0].items.iter().all(|i| !matches!(&i.kind, coppercraft_model::pcb::Kind::Pour(p) if p.settings.pads.is_some())));
        assert!(s.run("pcb.pour.set", json!({"ids": ids, "points": area})).is_err());
        assert!(s.run("pcb.pour.set", json!({"name": "A"})).is_err());
    }

    #[test]
    fn gnd_pour_on_the_led_board_bottom() {
        let mut s = led();
        let r = s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "bottom", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"], [0, "15mm"]]})).unwrap();
        let id = r["id"].as_u64().unwrap();
        let area = r["area_mm2"].as_f64().unwrap();
        assert!(area > 250.0 && area < 375.0, "{r}");
        assert_eq!(r["islands"], 1, "{r}");
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert_eq!(drc["count"], 0, "{drc}");
        assert_eq!(drc["stale_pours"], json!([]), "{drc}");

        // Moving copper under the pour makes it stale until it is repoured.
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["15mm", "12mm"], ["20mm", "12mm"]], "width": "0.3mm", "net": "VIN"})).unwrap();
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert_eq!(drc["stale_pours"], json!([id]), "{drc}");
        let r = s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        assert!(r["pours"][0]["area_mm2"].as_f64().unwrap() < area);
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert_eq!(drc["stale_pours"], json!([]), "{drc}");

        // Direct connect fills more; then remove it, and undo brings it back.
        let r = s.run("pcb.pour.set", json!({"board": 0, "id": id, "settings": {"connect": "direct"}})).unwrap();
        assert!(r["area_mm2"].as_f64().unwrap() > 0.0);
        // The style is saved with the pour, so the pour is not stale against the board rules.
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert_eq!(drc["stale_pours"], json!([]), "{drc}");
        let line = serde_json::to_string(&s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind).unwrap();
        assert!(line.contains(r#""settings":{"pads":{"style":"direct"}}"#), "{line}");
        s.run("pcb.pour.remove", json!({"board": 0, "id": id})).unwrap();
        assert!(!s.project.boards[0].items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pour(_))));
        s.undo();
        assert!(s.project.boards[0].items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pour(_))));

        let e = s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "inner", "points": [[0, 0], ["1mm", 0], ["1mm", "1mm"]]})).unwrap_err();
        assert!(e.to_string().contains("use top, bottom, a copper number"), "{e}");
    }

    /// pcb.drc compares the hashes stored on the pours and never pours: a part moved under a
    /// pour makes that pour stale (one violation), silk text does not, and the hash survives a
    /// save and load.
    #[test]
    fn drc_never_pours_and_only_copper_near_a_pour_makes_it_stale() {
        let mut s = crate::session();
        let script: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../../../examples/usb_led_board.json")).unwrap();
        // Up to the pours; the rest saves and writes outputs.
        let upto = script.iter().position(|c| c["command"] == "pcb.drc").unwrap();
        s.run_script(&json!(script[..upto])).unwrap();
        let pours = coppercraft_pour::pour_ids(&s.project.boards[0]);
        assert_eq!(pours.len(), 2);
        let drc = |s: &mut Session| {
            let before = coppercraft_pour::fills_poured();
            let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
            assert_eq!(coppercraft_pour::fills_poured(), before, "pcb.drc poured a fill");
            let stale: Vec<u64> = serde_json::from_value(drc["stale_pours"].clone()).unwrap();
            let flagged = drc["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "unpoured_polygon" || v["kind"] == "pour_out_of_date").count();
            assert_eq!(flagged, stale.len(), "one violation per stale pour: {drc}");
            stale
        };
        assert_eq!(drc(&mut s), Vec::<u64>::new());

        s.run("pcb.place.text", json!({"board": 0, "at": ["30mm", "26mm"], "text": "NOT COPPER", "height": "1mm"})).unwrap();
        assert_eq!(drc(&mut s), Vec::<u64>::new(), "silk text made a pour stale");
        let text = serde_json::to_string(&s.project.boards[0]).unwrap();
        s.project.boards[0] = serde_json::from_str(&text).unwrap();
        assert_eq!(drc(&mut s), Vec::<u64>::new(), "the hash did not survive a save and load");

        // R3 is a top side 0603: the top pour goes stale, the bottom one does not (it was drawn
        // last, so it is first in the order).
        s.run("pcb.component.place", json!({"board": 0, "designator": "R3", "at": ["30mm", "21.5mm"]})).unwrap();
        assert_eq!(drc(&mut s), vec![pours[1].0]);
        s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        assert_eq!(drc(&mut s), Vec::<u64>::new());
    }

    /// An Altium polygon comes in with Altium's fill taken as current: pcb.drc reports no out of
    /// date pour until copper near it changes.
    #[test]
    fn an_imported_pour_is_current_until_something_changes() {
        use coppercraft_altium::ole::Compound;
        use coppercraft_altium::pcb::{PcbDoc, PropRecord, Record, Region};
        let dir = std::env::temp_dir().join(format!("coppercraft-pour-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Board.PcbDoc");
        let mut doc = PcbDoc::from_compound(Compound::default());
        doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer")]));
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "GND")]));
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "VCC")]));
        let corners = [(0, 0), (1000, 0), (1000, 1000), (0, 1000)];
        let mut poly: Vec<(String, String)> = vec![("LAYER".into(), "TOP".into()), ("NET".into(), "0".into()), ("NAME".into(), "GND".into())];
        for (i, (x, y)) in corners.iter().enumerate() {
            poly.push((format!("KIND{i}"), "0".into()));
            poly.push((format!("VX{i}"), format!("{x}mil")));
            poly.push((format!("VY{i}"), format!("{y}mil")));
        }
        doc.polygons_mut().push(PropRecord::from_pairs(&poly));
        // Altium's fill: one region of polygon 0, 20 mil inside the outline (1 mil = 10000 units).
        let mut sub = vec![1u8, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0];
        sub.extend_from_slice(PropRecord::from_pairs(&[("V7_LAYER", "TOP"), ("KIND", "0")]).raw());
        sub.extend_from_slice(&4u32.to_le_bytes());
        for (x, y) in [(20.0, 20.0), (980.0, 20.0), (980.0, 980.0), (20.0, 980.0)] {
            sub.extend_from_slice(&(x * 1e4f64).to_le_bytes());
            sub.extend_from_slice(&(y * 1e4f64).to_le_bytes());
        }
        let mut raw = vec![11u8];
        raw.extend_from_slice(&(sub.len() as u32).to_le_bytes());
        raw.extend(sub);
        doc.regions_mut().push(Region::from_raw(raw));
        doc.to_compound().write(&path).unwrap();

        let mut s = crate::session();
        s.run("project.import_altium", json!({"path": path})).unwrap();
        let b = &s.project.boards[0];
        let fill = b.items.iter().find_map(|i| match &i.kind { coppercraft_model::pcb::Kind::Pour(p) => Some(p.fill.len()), _ => None });
        assert_eq!(fill, Some(1), "the pour came in with Altium's fill");
        let out_of_date = |s: &mut Session| {
            let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
            drc["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "pour_out_of_date" || v["kind"] == "unpoured_polygon").count()
        };
        assert_eq!(out_of_date(&mut s), 0);
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "net": "VCC", "width": "10mil", "points": [["300mil", "500mil"], ["700mil", "500mil"]]})).unwrap();
        assert_eq!(out_of_date(&mut s), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A polygon Altium never poured has no copper to take as current, so it stays unpoured.
    #[test]
    fn an_imported_empty_polygon_is_not_exported() {
        use coppercraft_altium::ole::Compound;
        use coppercraft_altium::pcb::{PcbDoc, PropRecord};
        let dir = std::env::temp_dir().join(format!("coppercraft-pour-bare-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Board.PcbDoc");
        let mut doc = PcbDoc::from_compound(Compound::default());
        // With the board's outline, which Gerbers need: adding one later would itself date the pour.
        doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer"), ("KIND0", "0"), ("VX0", "0mil"), ("VY0", "0mil"), ("KIND1", "0"), ("VX1", "1000mil"), ("VY1", "0mil"), ("KIND2", "0"), ("VX2", "1000mil"), ("VY2", "1000mil")]));
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "GND")]));
        doc.polygons_mut().push(PropRecord::from_pairs(&[("LAYER", "TOP"), ("NET", "0"), ("NAME", "Ground"), ("KIND0", "0"), ("VX0", "0mil"), ("VY0", "0mil"), ("KIND1", "0"), ("VX1", "900mil"), ("VY1", "0mil"), ("KIND2", "0"), ("VX2", "900mil"), ("VY2", "900mil")]));
        doc.to_compound().write(&path).unwrap();

        let mut s = crate::session();
        s.run("project.import_altium", json!({"path": path})).unwrap();
        // Altium's "UnpouredPolygon" rule, which this hand-made file lacks.
        use coppercraft_model::rules::{Rule, RuleKind};
        s.project.boards[0].rules.push(Rule::new(RuleKind::ModifiedPolygon, "UnpouredPolygon", 1));
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert!(drc["violations"].as_array().unwrap().iter().any(|v| v["kind"] == "unpoured_polygon" && v["message"].as_str().unwrap().contains("has not been poured")), "{drc}");
        let err = s.run("export.gerbers", json!({"dir": dir.join("out")})).unwrap_err().to_string();
        let id = s.project.boards[0].items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pour(_))).unwrap().id.0;
        assert!(err.contains("\"Ground\"") && err.contains(&format!("pcb.pour.repour {{\"board\": 0, \"ids\": [{id}]}}")), "{err}");
        assert!(!dir.join("out").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_via_dropped_on_a_pour_stitches_it() {
        let mut s = led();
        s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "bottom", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"], [0, "15mm"]]})).unwrap();
        let r = s.run("pcb.place.via", json!({"board": 0, "at": ["2mm", "2mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        assert_eq!(r["net"], "GND", "{r}");
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert_eq!(drc["count"], 0, "{drc}");
        assert_eq!(drc["stale_pours"], json!([]), "{drc}");
        // Off the copper it has no net, and the pour clears around it.
        let r = s.run("pcb.place.via", json!({"board": 0, "at": ["40mm", "2mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        assert_eq!(r["net"], json!(null), "{r}");
    }

    #[test]
    fn a_gnd_pad_in_a_gnd_pour_gets_spokes_in_the_fill_and_the_gerber() {
        use coppercraft_model::geom::{Coord, Point, pt};
        let mut s = led();
        s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "top", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"], [0, "15mm"]]})).unwrap();
        let b = &s.project.boards[0];
        let gnd = b.net("GND").unwrap();
        let (fill, gap, spoke) = b.items.iter().find_map(|i| match &i.kind {
            coppercraft_model::pcb::Kind::Pour(p) => match coppercraft_pour::Settings::from_board(b).with_pour(&p.settings).pads {
                coppercraft_pour::Connect::Relief { air_gap, conductor_width, .. } => Some((p.fill.clone(), air_gap, conductor_width)),
                other => panic!("a new pour connects pads by relief, not {other:?}"),
            },
            _ => None,
        }).unwrap();
        let in_fill = |q: Point| fill.iter().any(|g| g.contains(q));
        let files = coppercraft_gerber::render(b, &coppercraft_gerber::Options::default());
        let (name, text) = files.iter().find(|(n, _)| n.ends_with("F_Cu.gbr")).unwrap();
        let cu = coppercraft_gerber::read::read_text(name, text);
        let mut pads = 0;
        for c in &b.components {
            let xf = c.placement.xf();
            for it in &c.footprint.items {
                let coppercraft_model::pcb::Kind::Pad(p) = &it.kind else { continue };
                if p.net.or(it.net) != Some(gnd) || !matches!(p.layer, coppercraft_model::pcb::Layer::Copper(0) | coppercraft_model::pcb::Layer::MultiLayer) {
                    continue;
                }
                pads += 1;
                // A point in the pad's own frame, on the board.
                let at = |x: f64, y: f64| xf.apply(p.at + pt(x as Coord, y as Coord).rotated(p.angle));
                let (hx, hy, g) = (p.size.x as f64 / 2.0, p.size.y as f64 / 2.0, gap as f64);
                let axes = [at(hx + g / 2.0, 0.0), at(-hx - g / 2.0, 0.0), at(0.0, hy + g / 2.0), at(0.0, -hy - g / 2.0)];
                let spokes = axes.iter().filter(|q| in_fill(**q)).count();
                assert!(spokes >= 2, "{}.{} has {spokes} spokes in the fill", c.designator, p.name);
                for q in axes {
                    assert_eq!(cu.dark_at(q), in_fill(q), "{}.{} spoke at {q:?}: Gerber and fill disagree", c.designator, p.name);
                }
                // Beside the pad, off the spokes, the air gap is empty in both.
                let side = if p.shape == coppercraft_model::pcb::PadShape::Round {
                    let d = (hx + g / 2.0) * std::f64::consts::FRAC_1_SQRT_2;
                    at(d, d)
                } else {
                    let off = hy.min(hx) * 0.6;
                    assert!(off > spoke as f64 / 2.0 + 20_000.0, "{}.{} is too small to probe beside its spoke", c.designator, p.name);
                    at(hx + g / 2.0, off)
                };
                assert!(!in_fill(side) && !cu.dark_at(side), "{}.{} air gap at {side:?}", c.designator, p.name);
                assert!(cu.dark_at(at(0.0, 0.0)), "{}.{} itself", c.designator, p.name);
            }
        }
        assert!(pads >= 1, "the LED board has a GND pad on top");
    }

    /// A layer number places a pour on the plane an imported stack lists there, and the split it
    /// makes is right in the fill, the DRC and the Gerber alike (#816).
    #[test]
    fn a_pour_added_by_layer_number_splits_an_internal_plane() {
        use coppercraft_model::geom::{mm, pt};
        use coppercraft_model::pcb::{Kind, Layer, LayerStack, StackKind, StackLayer};
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["10mm", "10mm"]})).unwrap();
        let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        s.project.boards[0].stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Plane(1), StackKind::Plane), sl(Layer::Copper(3), StackKind::Signal)] };
        for (net, at) in [("GND", ["2mm", "5mm"]), ("VCC", ["6.5mm", "5mm"]), ("VCC", ["8.5mm", "5mm"])] {
            s.run("pcb.place.via", json!({"board": 0, "net": net, "at": at, "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        }
        let whole = s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": 2, "points": [[0, 0], ["10mm", 0], ["10mm", "10mm"], [0, "10mm"]]})).unwrap();
        // It is on the plane as the stack names it, so the plane's tab shows it (#839).
        assert!(s.project.boards[0].items.iter().all(|i| !matches!(&i.kind, Kind::Pour(p) if p.layer != Layer::Plane(1))));
        let split = s.run("pcb.pour.add", json!({"board": 0, "net": "VCC", "layer": 2, "points": [["5mm", 0], ["10mm", 0], ["10mm", "10mm"], ["5mm", "10mm"]]})).unwrap();
        assert!(split.get("warning").is_none(), "{split}");
        // The plane is up to date around its new split, with no repour (#839).
        assert_eq!(split["stale_pours"], json!([]), "{split}");
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert_eq!(drc["count"], 0, "{}", drc["violations"]);
        let b = &s.project.boards[0];
        let fills: Vec<_> = [&whole, &split].iter().map(|v| {
            let id = v["id"].as_u64().unwrap();
            b.items.iter().find_map(|i| match &i.kind { Kind::Pour(p) if i.id.0 == id => Some(p.fill.clone()), _ => None }).unwrap()
        }).collect();
        let files = coppercraft_gerber::render(b, &coppercraft_gerber::Options::default());
        let (name, text) = files.iter().find(|(n, _)| n.contains("In2")).unwrap_or_else(|| panic!("{:?}", files.iter().map(|f| &f.0).collect::<Vec<_>>()));
        let cu = coppercraft_gerber::read::read_text(name, text);
        for i in 0..400 {
            let q = pt(mm(0.26) + mm(0.5) * (i % 20), mm(0.26) + mm(0.5) * (i / 20));
            let on: Vec<bool> = fills.iter().map(|f| f.iter().any(|g| g.contains(q))).collect();
            assert!(on != [true, true], "both nets fill {q:?}");
            assert_eq!(cu.dark_at(q), on.contains(&true), "the Gerber and the fills disagree at {q:?}");
        }
        assert!(fills[1].iter().any(|g| g.contains(pt(mm(7.5), mm(2.0)))) && fills[0].iter().any(|g| g.contains(pt(mm(2.0), mm(2.0)))));
    }

    /// A board with an internal plane of GND, a VCC split in each of three corners of it, and vias.
    fn split_plane() -> (crate::Session, Vec<u64>) {
        use coppercraft_model::pcb::{Layer, LayerStack, StackKind, StackLayer};
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["60mm", "60mm"]})).unwrap();
        let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        s.project.boards[0].stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Plane(1), StackKind::Plane), sl(Layer::Copper(3), StackKind::Signal)] };
        for (net, x, y) in [("GND", 30, 30), ("VCC", 5, 5), ("VCC", 55, 55), ("VCC", 5, 55), ("3V3", 45, 8), ("GND", 40, 8), ("VCC", 28, 20)] {
            s.run("pcb.place.via", json!({"board": 0, "net": net, "at": [format!("{x}mm"), format!("{y}mm")], "diameter": "1.4mm", "hole": "1mm"})).unwrap();
        }
        let mut ids = vec![add_split(&mut s, "GND", (0, 0), (60, 60))];
        for (x, y) in [(2, 2), (50, 50), (2, 50)] {
            ids.push(add_split(&mut s, "VCC", (x, y), (x + 8, y + 8)));
        }
        assert!(coppercraft_pour::stale(&s.project.boards[0]).is_empty());
        (s, ids)
    }

    fn add_split(s: &mut crate::Session, net: &str, a: (u32, u32), b: (u32, u32)) -> u64 {
        let q = |x: u32, y: u32| [format!("{x}mm"), format!("{y}mm")];
        s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": 1, "points": [q(a.0, a.1), q(b.0, a.1), q(b.0, b.1), q(a.0, b.1)]})).unwrap()["id"].as_u64().unwrap()
    }

    /// Each pour's fill, by id.
    fn fills(s: &crate::Session) -> Vec<(u64, Vec<coppercraft_model::geom::Polygon>)> {
        s.project.boards[0].items.iter().filter_map(|i| match &i.kind { pcb::Kind::Pour(p) => Some((i.id.0, p.fill.to_vec())), _ => None }).collect()
    }

    /// Every fill is what a repour of the whole board gives.
    fn as_repoured(s: &crate::Session, why: &str) {
        let mut all = s.clone();
        all.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        assert!(fills(&all) == fills(s), "{why}: a full repour changes a fill");
        assert!(coppercraft_pour::stale(&s.project.boards[0]).is_empty(), "{why}");
    }

    /// The window counts the out-of-date pours itself, so its edits do not work them out for
    /// their replies. A command about pours still says them, and so does a script anywhere.
    #[test]
    fn only_an_edit_whose_owner_watches_the_pours_leaves_them_unnamed() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "net": "GND", "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let pour = s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": 0, "points": [["1mm", "1mm"], ["39mm", "1mm"], ["39mm", "29mm"], ["1mm", "29mm"]]})).unwrap()["id"].clone();
        s.refill_pours = false;
        for (watches, named) in [(false, json!([pour])), (true, json!([]))] {
            s.watches_pours = watches;
            let r = s.run("pcb.place.via", json!({"board": 0, "net": "VCC", "at": ["20mm", "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
            assert_eq!(r["stale_pours"], named, "watches {watches}");
            assert_eq!(coppercraft_pour::stale(&s.project.boards[0]).len(), 1);
            assert_eq!(s.run("pcb.pour.set", json!({"board": 0, "id": pour, "order": 1})).unwrap()["stale_pours"], json!([pour]), "a command about pours");
            s.undo();
            s.undo();
        }
    }

    /// A plane follows a split that is added, moved, reshaped or deleted, in the app as in a
    /// script, where the split was and where it is; the splits it does not reach are not filled
    /// again (#839).
    #[test]
    fn a_plane_follows_its_splits_and_leaves_the_far_ones_alone() {
        for refill in [true, false] {
            let (mut s, _) = split_plane();
            s.refill_pours = refill;
            let before = coppercraft_pour::fills_poured();
            let id = add_split(&mut s, "3V3", (42, 4), (50, 12));
            // The new split, and the plane round it.
            assert!(coppercraft_pour::fills_poured() - before <= 3, "{} fills", coppercraft_pour::fills_poured() - before);
            as_repoured(&s, "added");
            let items = json!([{"in": "board", "board": 0, "id": id}]);
            for (cmd, v) in [
                ("edit.move", json!({"items": items, "dx": "-20mm", "dy": "25mm"})),
                ("edit.rotate", json!({"items": items, "angle": 30})),
                ("pcb.pour.set", json!({"board": 0, "id": id, "points": [["15mm", "15mm"], ["35mm", "15mm"], ["35mm", "35mm"]]})),
                ("pcb.polygon.vertex", json!({"board": 0, "id": id, "index": 0, "to": ["18mm", "12mm"]})),
                ("pcb.pour.set", json!({"board": 0, "id": id, "net": "VCC"})),
                ("edit.delete", json!({"items": items})),
            ] {
                let was = fills(&s);
                let r = s.run(cmd, v).unwrap_or_else(|e| panic!("{cmd}: {e}"));
                assert!(r.get("stale_pours").is_none_or(|v| *v == json!([])), "{cmd}: {r}");
                assert!(fills(&s) != was, "{cmd} changed no fill");
                as_repoured(&s, cmd);
            }
            s.undo();
            as_repoured(&s, "undo of the delete");
            s.run("pcb.pour.remove", json!({"board": 0, "id": id})).unwrap();
            as_repoured(&s, "removed");
        }
    }

    /// The same on a board made here, whose planes are numbered copper layers. Its other pours still
    /// wait for a repour (#839).
    #[test]
    fn a_plane_of_a_board_made_here_follows_its_splits() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["60mm", "60mm"]})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", {"name": "GND", "kind": "plane"}, {"name": "PWR", "kind": "plane"}, "Bottom Layer"]})).unwrap();
        s.refill_pours = false;
        for (net, x, y) in [("GND", 30, 30), ("VCC", 5, 5), ("3V3", 45, 8)] {
            s.run("pcb.place.via", json!({"board": 0, "net": net, "at": [format!("{x}mm"), format!("{y}mm")], "diameter": "1.4mm", "hole": "1mm"})).unwrap();
        }
        let square = |x: u32, y: u32, w: u32| json!([[format!("{x}mm"), format!("{y}mm")], [format!("{}mm", x + w), format!("{y}mm")], [format!("{}mm", x + w), format!("{}mm", y + w)], [format!("{x}mm"), format!("{}mm", y + w)]]);
        let mut add = |net: &str, layer: Value, points: Value| s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": layer, "points": points})).unwrap();
        let top = add("GND", json!("top"), square(0, 0, 60));
        add("GND", json!("GND"), square(0, 0, 60));
        assert_eq!(add("VCC", json!("gnd"), square(2, 2, 8))["stale_pours"], json!([]));
        let split = add("3V3", json!(1), square(42, 4, 8));
        assert_eq!(split["stale_pours"], json!([]));
        assert_eq!(add("VCC", json!("top"), square(2, 2, 8))["stale_pours"], json!([top["id"]]), "an ordinary pour waits for a repour");
        s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        for (cmd, v) in [("pcb.pour.set", json!({"board": 0, "id": split["id"], "points": square(40, 2, 12)})), ("pcb.pour.remove", json!({"board": 0, "id": split["id"]}))] {
            let was = fills(&s);
            s.run(cmd, v).unwrap();
            assert!(fills(&s) != was, "{cmd} changed no fill");
            as_repoured(&s, cmd);
        }
    }

    /// In the app a changed split refills the plane it is in and no ordinary pour, nor another
    /// plane, though both wait for a repour; a via moved through all of them refills nothing.
    #[test]
    fn a_split_refills_its_own_plane_and_never_an_ordinary_pour() {
        let (mut s, ids) = split_plane();
        let mut others = vec![];
        for layer in [json!("top"), json!(2)] {
            others.push(s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": layer, "points": [[0, 0], ["60mm", 0], ["60mm", "60mm"], [0, "60mm"]]})).unwrap()["id"].as_u64().unwrap());
        }
        s.refill_pours = false;
        let (was, poured) = (fills(&s), coppercraft_pour::fills_poured());
        let via = s.project.boards[0].items.iter().find(|i| matches!(&i.kind, pcb::Kind::Via(v) if v.at == coppercraft_model::geom::pt(28_000_000, 20_000_000))).unwrap().id.0;
        s.run("edit.move", json!({"items": [{"in": "board", "board": 0, "id": via}], "dx": "1mm", "dy": "1mm"})).unwrap();
        assert!(fills(&s) == was && coppercraft_pour::fills_poured() == poured, "a moved via refilled a pour");
        let waits = |s: &crate::Session| others.iter().all(|i| coppercraft_pour::stale(&s.project.boards[0]).contains(&Id(*i)));
        assert!(waits(&s));
        let id = add_split(&mut s, "3V3", (42, 4), (50, 12));
        let items = json!([{"in": "board", "board": 0, "id": id}]);
        let mut before = was;
        for (cmd, v) in [("", json!(null)), ("edit.move", json!({"items": items, "dx": "-10mm", "dy": "5mm"})), ("edit.delete", json!({"items": items}))] {
            if !cmd.is_empty() {
                s.run(cmd, v).unwrap();
            }
            let now = fills(&s);
            let changed: Vec<u64> = before.iter().filter(|x| now.iter().any(|n| n.0 == x.0 && n.1 != x.1)).map(|x| x.0).filter(|i| *i != id).collect();
            assert_eq!(changed, [ids[0]], "{cmd}");
            assert!(waits(&s), "{cmd}");
            before = now;
        }
    }

    /// A pour that was out of date before and that the split does not reach stays so, and is named.
    #[test]
    fn a_split_leaves_a_far_pour_that_was_out_of_date_as_it_was() {
        let (mut s, ids) = split_plane();
        // The last one to pour, so no other but the plane counts its fill.
        let far = ids[1];
        for i in s.project.boards[0].items.iter_mut().filter(|i| i.id.0 == far) {
            if let pcb::Kind::Pour(p) = &mut i.kind { p.poured = 1; p.fill.clear(); }
        }
        let r = s.run("pcb.pour.add", json!({"board": 0, "net": "3V3", "layer": 1, "points": [["42mm", "4mm"], ["50mm", "4mm"], ["50mm", "12mm"]]})).unwrap();
        assert_eq!(r["stale_pours"], json!([far]), "{r}");
        assert_eq!(coppercraft_pour::stale(&s.project.boards[0]), [Id(far)]);
        assert!(fills(&s).iter().any(|(id, f)| *id == far && f.is_empty()));
    }

    /// Copper deleted along with a split may change a far pour: that one is out of date, not hidden.
    #[test]
    fn a_far_pour_changed_by_the_same_edit_is_not_called_current() {
        let (mut s, ids) = split_plane();
        let split = add_split(&mut s, "3V3", (42, 4), (50, 12));
        let via = s.project.boards[0].items.iter().find(|i| matches!(&i.kind, pcb::Kind::Via(v) if v.at == coppercraft_model::geom::pt(55_000_000, 55_000_000))).unwrap().id.0;
        s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": split}, {"in": "board", "board": 0, "id": via}]})).unwrap();
        assert!(coppercraft_pour::stale(&s.project.boards[0]).contains(&Id(ids[2])));
    }

    #[test]
    fn a_repour_lists_the_pours_that_lost_most_of_their_copper() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "20mm"]})).unwrap();
        let square = |x0: u32, y0: u32, x1: u32, y1: u32| json!([[format!("{x0}mm"), format!("{y0}mm")], [format!("{x1}mm"), format!("{y0}mm")], [format!("{x1}mm"), format!("{y1}mm")], [format!("{x0}mm"), format!("{y1}mm")]]);
        let placed = |s: &mut Session, x0: u32, y0: u32, x1: u32, y1: u32| s.run("pcb.pour.add", json!({"board": 0, "layer": "top", "points": square(x0, y0, x1, y1), "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap();
        let half = placed(&mut s, 2, 2, 12, 18);
        let whole = placed(&mut s, 20, 2, 34, 18);
        let first = s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        assert!(first.get("shrunk").is_none(), "{first}");
        let before = first["pours"].as_array().unwrap().iter().find(|p| p["id"] == half).unwrap()["area_mm2"].as_f64().unwrap();
        s.run("pcb.place.keepout", json!({"board": 0, "layer": "top", "a": ["2mm", "2mm"], "b": ["8mm", "18mm"]})).unwrap();
        let r = s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        let shrunk = r["shrunk"].as_array().unwrap();
        assert_eq!(shrunk.len(), 1, "{r}");
        let item = &shrunk[0];
        assert_eq!((&item["id"], &item["name"], &item["net"], &item["layer"]), (&json!(half), &json!("Polygon 1"), &json!(null), &json!("top")), "{item}");
        assert!((item["before_mm2"].as_f64().unwrap() - before).abs() < 0.01, "{item}");
        assert!(item["after_mm2"].as_f64().unwrap() < item["before_mm2"].as_f64().unwrap() / 2.0, "{item}");
        assert!(!shrunk.iter().any(|p| p["id"] == whole), "{r}");

        s.run("pcb.place.keepout", json!({"board": 0, "layer": "top", "a": ["8mm", "2mm"], "b": ["12mm", "18mm"]})).unwrap();
        let r = s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        let shrunk = r["shrunk"].as_array().unwrap();
        let item = shrunk.iter().find(|p| p["id"] == half).unwrap();
        assert_eq!(item["after_mm2"], json!(0.0), "{r}");
        assert!(!shrunk.iter().any(|p| p["id"] == whole), "{r}");

        let r = s.run("pcb.pour.set", json!({"board": 0, "id": whole, "points": square(20, 2, 24, 18)})).unwrap();
        let item = r["shrunk"].as_array().unwrap().iter().find(|p| p["id"] == whole).unwrap();
        assert!(item["after_mm2"].as_f64().unwrap() < item["before_mm2"].as_f64().unwrap() / 2.0, "{r}");
    }

    #[test]
    fn setting_a_pour_refills_the_later_pours_it_puts_out_of_date() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        let pour = |s: &mut crate::Session, net: &str, x0: &str, x1: &str| s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": "top", "points": [[x0, "2mm"], [x1, "2mm"], [x1, "18mm"], [x0, "18mm"]], "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap();
        let g = pour(&mut s, "GND", "2mm", "20mm");
        let v = pour(&mut s, "VIN", "10mm", "28mm");
        s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        let r = s.run("pcb.pour.set", json!({"board": 0, "id": v, "net": "GND"})).unwrap();
        assert_eq!(r["stale_pours"], json!([]), "{r}");
        as_repoured(&s, "a changed net refills the pours after it");
        s.run("pcb.pour.set", json!({"board": 0, "id": v, "net": "VIN"})).unwrap();
        as_repoured(&s, "back to VIN");
        // A changed outline refills VIN first; the GND pour after it is only out of date once that fill exists.
        let r = s.run("pcb.pour.set", json!({"board": 0, "id": v, "points": [["12mm", "4mm"], ["26mm", "4mm"], ["26mm", "16mm"], ["12mm", "16mm"]]})).unwrap();
        assert_eq!(r["stale_pours"], json!([]), "{r}");
        as_repoured(&s, "a changed outline refills the pours after it");
        // In the app the edit waits and names every pour it puts out of date.
        s.refill_pours = false;
        let r = s.run("pcb.pour.set", json!({"board": 0, "id": v, "net": "GND"})).unwrap();
        let mut said: Vec<u64> = serde_json::from_value(r["stale_pours"].clone()).unwrap();
        said.sort_unstable();
        let mut want = vec![g, v];
        want.sort_unstable();
        assert_eq!(said, want, "{r}");
    }
}
