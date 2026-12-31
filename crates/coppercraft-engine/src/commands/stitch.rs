//! Tools > Teardrops and Tools > Via Stitching/Shielding: copper added after routing. Every piece
//! is checked against the board as it will be once the pours are refilled around it, and anything
//! DRC still flags is taken out again, so a board that was clean stays clean. The fills themselves
//! change only when `Session::refill_pours` says so.

use super::pour::Touched;
use super::{Len, P, board_mut};
use crate::{Command, Error, Result, Session, Sel, params};
use coppercraft_model::geom::Rect;
use coppercraft_model::{Id, pcb};
use coppercraft_route::{Anchor, TeardropOptions, ViaSpec};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_TEARDROPS, &PCB_VIA_STITCH, &PCB_VIA_SHIELD, &PCB_VIA_STITCH_REMOVE]
}

fn net(b: &pcb::Board, name: &str) -> Result<pcb::NetId> {
    b.net(name).ok_or_else(|| Error::Refused(format!("no net {name} on the board (net names are case sensitive; inspect.nets lists them)")))
}

/// Refill every pour when `refill` says so, else say which the change put out of date.
fn repour(b: &mut pcb::Board, refill: bool) -> Result<Touched> {
    let ids = if refill { coppercraft_pour::pour_ids(b) } else { coppercraft_pour::stale(b) };
    super::pour::touch(b, ids, refill)
}

/// Refill the pours whose fill is out of date on `b`, keeping the others as they are.
fn repour_changed(b: &mut pcb::Board) -> Result<Vec<Id>> {
    let ids = coppercraft_pour::pour_ids(b);
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let set = coppercraft_pour::Settings::from_board(b);
    coppercraft_pour::repour_changed(b, &ids, &set).map_err(|e| Error::Refused(format!("could not repour the pours this changes: {e}")))
}

fn cancelled() -> Error {
    Error::Refused("cancelled, nothing was changed".into())
}

/// Stop for Cancel, or go on with the step shown.
fn going(step: &str, done: usize, total: usize) -> Result<()> {
    if coppercraft_model::progress::report(step, done, total) {
        Ok(())
    } else {
        Err(cancelled())
    }
}

/// Run `work` with its reports going to the one that is listening, keeping Cancel once said so a
/// step inside work that cannot stop still ends here. Returns whether it was cancelled.
fn watching<T>(work: impl FnOnce() -> T) -> (T, bool) {
    let Some(to) = coppercraft_model::progress::sink() else { return (work(), false) };
    let stopped = Arc::new(AtomicBool::new(false));
    let flag = stopped.clone();
    let through: coppercraft_model::progress::Sink = Arc::new(move |step, done, total| {
        if flag.load(Ordering::Relaxed) {
            return false;
        }
        let go = to(step, done, total);
        if !go {
            flag.store(true, Ordering::Relaxed);
        }
        go
    });
    let out = coppercraft_model::progress::watch(through, work);
    (out, stopped.load(Ordering::Relaxed))
}

fn all_teardrops(b: &pcb::Board, ids: &HashSet<Id>) -> bool {
    ids.iter().all(|id| b.items.iter().any(|i| i.id == *id && is_teardrop(i)))
}

/// Repour a copy of the board, then take out any of `new` that DRC flags there (an error that
/// names it), until none is. The copy's fills are kept when `refill` says so. Returns how many
/// were taken out, and what became of the pours.
fn settle(b: &mut pcb::Board, new: &mut Vec<Id>, refill: bool) -> Result<(usize, Touched)> {
    let (mut dropped, mut work) = (0, b.clone());
    let mut suspect: Option<HashSet<Id>> = None;
    loop {
        let pours = repour_changed(&mut work)?;
        let ids: HashSet<Id> = new.iter().copied().collect();
        let check: HashSet<Id> = match suspect.take() {
            None => ids.clone(),
            Some(_) if !pours.is_empty() => ids.clone(),
            Some(s) => s,
        };
        let bad: HashSet<Id> = if check.is_empty() {
            HashSet::new()
        } else if all_teardrops(&work, &ids) {
            going("Checking teardrops", 0, check.len())?;
            let bad = coppercraft_drc::check_near(&work, &check)
                .into_iter()
                .filter(|v| v.kind.severity() == "error" && v.kind != coppercraft_drc::Kind::Unrouted)
                .flat_map(|v| v.items)
                .filter_map(|r| match r {
                    coppercraft_drc::ItemRef::Item(id) if ids.contains(&id) => Some(id),
                    _ => None,
                })
                .collect();
            going("Checking teardrops", check.len(), check.len())?;
            bad
        } else {
            going("Checking the board", 0, 0)?;
            coppercraft_drc::check(&work)
                .into_iter()
                .filter(|v| v.kind.severity() == "error" && v.kind != coppercraft_drc::Kind::Unrouted)
                .flat_map(|v| v.items)
                .filter_map(|r| match r {
                    coppercraft_drc::ItemRef::Item(id) if ids.contains(&id) => Some(id),
                    _ => None,
                })
                .collect()
        };
        if bad.is_empty() {
            if refill {
                *b = work;
                let repoured: Vec<u64> = coppercraft_pour::pour_ids(b).iter().map(|i| i.0).collect();
                return Ok((dropped, Touched { repoured, ..Default::default() }));
            }
            return Ok((dropped, repour(b, false)?));
        }
        dropped += bad.len();
        work.items.retain(|i| !bad.contains(&i.id));
        b.items.retain(|i| !bad.contains(&i.id));
        new.retain(|id| !bad.contains(id));
        suspect = Some(HashSet::new());
    }
}

fn is_teardrop(i: &pcb::Item) -> bool {
    matches!(i.kind, pcb::Kind::Region { kind: pcb::RegionKind::Teardrop, .. })
}

fn selected(s: &Session, board: usize) -> HashSet<Id> {
    s.selection.iter().filter_map(|x| match x {
        Sel::Board { board: b, id } if *b == board => Some(Id(*id)),
        _ => None,
    }).collect()
}

fn unselect(s: &mut Session, board: usize, gone: &[Id]) {
    s.selection.retain(|x| !matches!(x, Sel::Board { board: b, id } if *b == board && gone.contains(&Id(*id))));
}

fn via_spec(b: &pcb::Board, n: pcb::NetId, d: Option<Len>, h: Option<Len>) -> Result<ViaSpec> {
    let pref = coppercraft_route::preferred_via(b, n);
    let v = ViaSpec { diameter: d.map_or(pref.diameter, |l| l.0), hole: h.map_or(pref.hole, |l| l.0) };
    if v.hole <= 0 || v.hole >= v.diameter {
        return Err(Error::Refused(format!("a via with a {:.3} mm hole in a {:.3} mm pad has no ring (make the hole smaller than the diameter)", coppercraft_model::geom::to_mm(v.hole), coppercraft_model::geom::to_mm(v.diameter))));
    }
    Ok(v)
}

/// Add through vias of `net` at `pts` and settle them; the result names what was kept.
fn add_vias(s: &mut Session, board: usize, n: pcb::NetId, v: ViaSpec, pts: Vec<coppercraft_model::geom::Point>, what: &str) -> Result<Value> {
    let ids: Vec<Id> = pts.iter().map(|_| s.project.new_id()).collect();
    let refill = s.refill_pours;
    let b = board_mut(s, board)?;
    let bottom = pcb::Layer::Copper(b.stack.copper_count().max(2) as u8 - 1);
    for (p, id) in pts.iter().zip(&ids) {
        b.items.push(pcb::Item { id: *id, origin: None, net: Some(n), kind: pcb::Kind::Via(pcb::Via { at: *p, diameter: v.diameter, hole: v.hole, from: pcb::Layer::Copper(0), to: bottom, mask: Default::default() }) }.into());
    }
    let mut kept = ids;
    let (settled, stopped) = watching(|| settle(b, &mut kept, refill));
    if stopped {
        return Err(cancelled());
    }
    let (dropped, pours) = settled?;
    if kept.is_empty() {
        let name = b.net_name(n).unwrap_or("?").to_string();
        return Err(Error::Refused(format!("no {what} via of {name} fits: every spot is too close to other copper, a keepout or the board edge, or outside {name}'s pour (try a smaller via or grid, or a bigger pour)")));
    }
    Ok(json!({"added": kept.len(), "dropped_by_drc": dropped, "ids": kept.iter().map(|i| i.0).collect::<Vec<_>>(), "repoured": pours.repoured, "stale_pours": pours.stale}))
}

cmd!(PCB_TEARDROPS, "pcb.teardrops", "Teardrops", "Add or remove teardrops: copper that widens a track where it meets a pad or via, so the joint survives drilling and flexing. `action` is \"add\" (the default; it replaces teardrops already in scope) or \"remove\"; `objects` picks \"vias\", \"tht\" (through-hole pads) and \"smd\" pads (all by default); `scope` \"selected\" limits it to the selected vias, components and tracks, and `nets` to some nets. `length` and `width` are fractions of the pad's width (1 = 100%). A teardrop that would come too close to other copper is left out; pours are repoured (in the app they wait for a repour, and `stale_pours` names them). Returns how many were added, removed and left out.", edits: true,
    example: json!({"board": 0, "action": "add", "objects": ["vias", "tht", "smd"], "scope": "all", "length": 1.0, "width": 1.0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, action: Option<String>, objects: Option<Vec<String>>, scope: Option<String>, nets: Option<Vec<String>>, length: Option<f64>, width: Option<f64> }
        let a: A = params("pcb.teardrops", v)?;
        let add = match a.action.as_deref().unwrap_or("add").to_ascii_lowercase().as_str() {
            "add" => true,
            "remove" => false,
            x => return Err(Error::Refused(format!("action `{x}` is not one (use \"add\" or \"remove\")"))),
        };
        let only = match a.scope.as_deref().unwrap_or("all").to_ascii_lowercase().as_str() {
            "all" => None,
            "selected" => {
                let sel = selected(s, a.board);
                if sel.is_empty() {
                    return Err(Error::Refused("scope is \"selected\" but nothing on the board is selected (select vias, components or tracks, or use scope \"all\")".into()));
                }
                Some(sel)
            }
            x => return Err(Error::Refused(format!("scope `{x}` is not one (use \"all\" or \"selected\")"))),
        };
        let mut objects = vec![];
        for o in a.objects.unwrap_or_else(|| vec!["vias".into(), "tht".into(), "smd".into()]) {
            objects.push(match o.to_ascii_lowercase().as_str() {
                "via" | "vias" => Anchor::Via,
                "tht" | "through_hole" | "through-hole" | "pads" => Anchor::Tht,
                "smd" | "smd_pads" => Anchor::Smd,
                x => return Err(Error::Refused(format!("`{x}` is not a teardrop object (use \"vias\", \"tht\" or \"smd\")"))),
            });
        }
        for (k, f) in [("length", a.length), ("width", a.width)] {
            if f.is_some_and(|f| !(0.1..=5.0).contains(&f)) {
                return Err(Error::Refused(format!("{k} is a fraction of the pad width between 0.1 and 5 (1 is 100%)")));
            }
        }
        let refill = s.refill_pours;
        let b = board_mut(s, a.board)?;
        let nets = match &a.nets {
            None => None,
            Some(ns) => Some(ns.iter().map(|n| net(b, n)).collect::<Result<Vec<_>>>()?),
        };
        // Teardrops in scope go first: removing them, or making them afresh.
        let before = b.items.len();
        let old: Vec<Id> = coppercraft_route::teardrops_in_scope(b, &objects, nets.as_deref(), only.as_ref());
        b.items.retain(|i| !old.contains(&i.id));
        let removed = before - b.items.len();
        if !add {
            let (pours, stopped) = watching(|| repour(b, refill));
            if stopped {
                return Err(cancelled());
            }
            let pours = pours?;
            unselect(s, a.board, &old);
            return Ok(json!({"removed": removed, "repoured": pours.repoured, "stale_pours": pours.stale}));
        }
        let o = TeardropOptions { objects, nets, only, length: a.length.unwrap_or(1.0), width: a.width.unwrap_or(1.0) };
        going("Placing teardrops", 0, 0)?;
        let (made, stopped) = watching(|| coppercraft_route::teardrops(b, &o));
        if stopped || made.cancelled {
            return Err(cancelled());
        }
        going("Checking teardrops", 0, 0)?;
        let ids: Vec<Id> = made.drops.iter().map(|_| s.project.new_id()).collect();
        let b = board_mut(s, a.board)?;
        for (t, id) in made.drops.into_iter().zip(&ids) {
            b.items.push(pcb::Item { id: *id, origin: None, net: Some(t.net), kind: pcb::Kind::Region { layer: t.layer, polygon: t.polygon, kind: pcb::RegionKind::Teardrop } }.into());
        }
        let mut kept = ids;
        let (settled, stopped) = watching(|| settle(b, &mut kept, refill));
        if stopped {
            return Err(cancelled());
        }
        let (dropped, pours) = settled?;
        unselect(s, a.board, &old);
        Ok(json!({"added": kept.len(), "removed": removed, "blocked": made.blocked + dropped, "ids": kept.iter().map(|i| i.0).collect::<Vec<_>>(), "repoured": pours.repoured, "stale_pours": pours.stale}))
    });

cmd!(PCB_VIA_STITCH, "pcb.via_stitch", "Add Stitching to Net", "Fill a net's pours with stitching vias on a `grid`, tying its copper on every layer together (usually GND). A via goes only where it sits wholly inside the net's pour and clears other copper, keepouts and the board edge; `area` ([[x1, y1], [x2, y2]]) or `pour` (an id) limits where. Via size defaults to the net's RoutingVias rule. Pours are repoured (in the app they wait for a repour, and `stale_pours` names them). Returns the new vias' ids; pcb.via_stitch.remove takes them out.", edits: true,
    example: json!({"board": 0, "net": "GND", "grid": "2.5mm", "diameter": "0.6mm", "hole": "0.3mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, net: String, grid: Option<Len>, diameter: Option<Len>, hole: Option<Len>, area: Option<[P; 2]>, pour: Option<u64> }
        let a: A = params("pcb.via_stitch", v)?;
        let b = board_mut(s, a.board)?;
        let n = net(b, &a.net)?;
        let via = via_spec(b, n, a.diameter, a.hole)?;
        let area = a.area.map(|[p, q]| Rect::new(p.pt(), q.pt()));
        let pours = a.pour.map(|p| vec![Id(p)]);
        if let Some(p) = a.pour
            && !b.items.iter().any(|i| i.id == Id(p) && matches!(i.kind, pcb::Kind::Pour(_)))
        {
            return Err(Error::Refused(format!("no pour {p} on the board (pcb.pour.repour with no id lists them)")));
        }
        let grid = a.grid.map_or(coppercraft_model::geom::mm(2.5), |g| g.0);
        let pts = coppercraft_route::stitch(b, n, grid, via, area, pours.as_deref()).map_err(Error::Refused)?;
        add_vias(s, a.board, n, via, pts, "stitching")
    });

cmd!(PCB_VIA_SHIELD, "pcb.via_shield", "Add Shielding", "Fence the tracks of `nets` (a clock, an RF line) with rows of vias of `net` (usually GND) each side, `pitch` apart. The vias go where they sit inside `net`'s pour and clear other copper; `distance` sets the offset from the track centre (default: half the track, the clearance, half the via and 0.05 mm). Pours are repoured (in the app they wait for a repour, and `stale_pours` names them). Returns the new vias' ids; pcb.via_stitch.remove takes them out.", edits: true,
    example: json!({"board": 0, "net": "GND", "nets": ["CLK"], "pitch": "1.5mm", "diameter": "0.6mm", "hole": "0.3mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, net: String, nets: Vec<String>, pitch: Option<Len>, diameter: Option<Len>, hole: Option<Len>, distance: Option<Len> }
        let a: A = params("pcb.via_shield", v)?;
        let b = board_mut(s, a.board)?;
        let n = net(b, &a.net)?;
        if a.nets.is_empty() {
            return Err(Error::Refused("name the nets to shield in `nets` (for example [\"CLK\"])".into()));
        }
        let shielded = a.nets.iter().map(|x| net(b, x)).collect::<Result<Vec<_>>>()?;
        if shielded.contains(&n) {
            return Err(Error::Refused(format!("{} cannot shield itself (pick the ground net as `net`)", a.net)));
        }
        let via = via_spec(b, n, a.diameter, a.hole)?;
        let pitch = a.pitch.map_or(coppercraft_model::geom::mm(1.5), |g| g.0);
        let pts = coppercraft_route::shield(b, n, &shielded, pitch, via, a.distance.map(|d| d.0)).map_err(Error::Refused)?;
        add_vias(s, a.board, n, via, pts, "shielding")
    });

cmd!(PCB_VIA_STITCH_REMOVE, "pcb.via_stitch.remove", "Remove Stitching Vias", "Remove stitching and shielding vias: vias (of `net`, or every net) that no track or arc on their net touches and that sit in no pad of their net. Pours are repoured (in the app they wait for a repour, and `stale_pours` names them). Returns how many went.", edits: true,
    example: json!({"board": 0, "net": "GND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, net: Option<String> }
        let a: A = params("pcb.via_stitch.remove", v)?;
        let refill = s.refill_pours;
        let b = board_mut(s, a.board)?;
        let n = a.net.as_deref().map(|x| net(b, x)).transpose()?;
        let gone: HashSet<Id> = coppercraft_route::stitching_vias(b, n).into_iter().collect();
        b.items.retain(|i| !gone.contains(&i.id));
        let pours = repour(b, refill)?;
        Ok(json!({"removed": gone.len(), "repoured": pours.repoured, "stale_pours": pours.stale}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn remove_stitching_keeps_vias_in_their_pads_and_under_their_tracks() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "size": ["3mm", "3mm"], "shape": "rect", "name": "EP", "net": "GND"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["20mm", "10mm"], ["30mm", "10mm"]], "width": "0.3mm", "net": "GND"})).unwrap();
        s.run("pcb.place.arc", json!({"board": 0, "layer": "top", "centre": ["40mm", "10mm"], "radius": "3mm", "start": 0, "end": 180, "width": "0.3mm", "net": "GND"})).unwrap();
        let mut via = |x: &str, y: &str| s.run("pcb.place.via", json!({"board": 0, "at": [x, y], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})).unwrap();
        via("10.8mm", "10.8mm"); // in the exposed pad
        via("25mm", "10mm"); // under the middle of the track
        via("40mm", "13mm"); // under the middle of the arc
        via("25mm", "20mm"); // on its own
        assert_eq!(s.run("pcb.via_stitch.remove", json!({})).unwrap()["removed"], 1);
    }
}
