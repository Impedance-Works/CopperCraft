//! Edit > Move > Re-Route and Route > Re-Route: rip up the run of copper between two pads and
//! route that connection again with pcb.route.

use super::board_mut;
use super::netedit::{At, copper};
use super::selmore::pieces;
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::{Id, pcb};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn all() -> Vec<&'static Command> {
    vec![&RE_ROUTE]
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    item: Option<u64>,
    #[serde(default)]
    through: Vec<Value>,
    mode: Option<String>,
}

fn is_routing(k: &pcb::Kind) -> bool {
    matches!(k, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. })
}

fn re_route(s: &mut Session, v: Value, cmd: &str) -> Result<Value> {
    let was = s.selection.clone();
    let out = re_route_item(s, v, cmd);
    if out.is_err() {
        s.selection = was;
    }
    out
}

fn re_route_item(s: &mut Session, v: Value, cmd: &str) -> Result<Value> {
    let a: A = params(cmd, v)?;
    let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
    let item = match a.item {
        Some(i) => i,
        None => s.selection.iter().find_map(|x| match x {
            Sel::Board { board, id } if *board == a.board && b.items.iter().any(|i| i.id.0 == *id && is_routing(&i.kind)) => Some(*id),
            _ => None,
        }).ok_or_else(|| Error::Refused("select a track of the connection to re-route first, or give `item`".into()))?,
    };
    let (l, width) = match b.items.iter().find(|i| i.id.0 == item).map(|i| &i.kind) {
        Some(pcb::Kind::Track { layer: pcb::Layer::Copper(l), width, .. } | pcb::Kind::Arc { layer: pcb::Layer::Copper(l), width, .. }) => (*l, *width),
        _ => return Err(Error::Refused(format!("item {item} is not a copper track or arc: pick a track of the connection"))),
    };
    let r = s.run("edit.select.physical_connection", json!({"board": a.board, "item": Sel::Board { board: a.board, id: item }, "replace": true}))?;
    let all: BTreeSet<u64> = r["items"].as_array().into_iter().flatten().filter_map(|x| x["id"].as_u64()).collect();
    let b = board_mut(s, a.board)?;
    let locked = b.locked_ids();
    let run: BTreeSet<u64> = all.iter().copied().filter(|id| !locked.contains(&coppercraft_model::Id(*id))).collect();
    // The part pads the run touches; it must join exactly two.
    let (ps, at) = (pieces(b, a.board), copper(b));
    let mut pads = BTreeSet::new();
    let mut shown = std::collections::BTreeMap::new();
    for (k, (p, d)) in ps.iter().enumerate() {
        let (Some(_), Some(At::Pad(ci, ii))) = (p.pad, at.get(k).copied()) else { continue };
        let touched = ps.iter().any(|(q, _)| matches!(q.sel, Some(Sel::Board { id, .. }) if all.contains(&id)) && q.touches(p));
        if let (true, pcb::Kind::Pad(pd)) = (touched, &b.components[ci].footprint.items[ii].kind) {
            let key = format!("{d}.{}", pd.name);
            shown.insert(key.clone(), coppercraft_drc::names::pad_name(d.as_str(), &pd.name));
            pads.insert(key);
        }
    }
    let pads: Vec<String> = pads.into_iter().collect();
    let [from, to] = pads.as_slice() else {
        let labels: Vec<String> = pads.iter().map(|p| shown.get(p).cloned().unwrap_or_else(|| p.clone())).collect();
        return Err(Error::Refused(format!("the copper run touches {} part pads ({}): re-route works on a run between two pads", pads.len(), if pads.is_empty() { "none".to_string() } else { labels.join(", ") })));
    };
    let (from, to) = (from.clone(), to.clone());
    let drops = coppercraft_route::teardrops_gone(b, &run.iter().map(|id| Id(*id)).collect());
    b.items.retain(|i| !run.contains(&i.id.0) && !drops.contains(&i.id));
    s.selection.retain(|x| !matches!(x, Sel::Board { id, .. } if run.contains(id)));
    let mut p = json!({"board": a.board, "from": from, "to": to, "layer": l, "width": width});
    if !a.through.is_empty() {
        p["through"] = json!(a.through);
    }
    if let Some(m) = a.mode {
        p["mode"] = json!(m);
    }
    let left_locked = all.len() - run.len();
    let mut r = s.run("pcb.route", p)?;
    r["removed"] = json!(run);
    r["left_locked"] = json!(left_locked);
    r["from"] = json!(from);
    r["to"] = json!(to);
    Ok(r)
}

cmd!(RE_ROUTE, "pcb.route.re_route", "Re-Route (Auto)", "Route a connection again: the run of tracks, arcs and vias joined to `item` (or the selected track) between two part pads is ripped up and pcb.route lays a new one on the same layer and width, through any `through` points, around other copper (`mode`: walkaround or shove). Returns `removed` ids and pcb.route's result. Locked copper is left in place; `left_locked` says how many. If the new route cannot be found nothing changes.", edits: true,
    example: json!({"board": 0, "item": 42}),
    run: |s, v| re_route(s, v, "pcb.route.re_route"));

#[cfg(test)]
mod tests {
    use crate::{Sel, Session};
    use serde_json::json;

    #[test]
    fn re_route_rips_up_the_run_and_routes_it_again() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        for (d, x) in [("R1", "10mm"), ("R2", "30mm")] {
            s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": [x, "15mm"], "designator": d})).unwrap();
        }
        s.run("pcb.design.netlist.edit_nets", json!({"add": ["N"], "pads": {"R1.2": "N", "R2.1": "N"}})).unwrap();
        s.run("pcb.route", json!({"from": "R1.2", "to": "R2.1", "width": "0.3mm"})).unwrap();
        let tracks = |s: &Session| s.project.boards[0].items.iter().filter(|i| super::is_routing(&i.kind)).map(|i| i.id.0).collect::<Vec<_>>();
        let old = tracks(&s);
        assert!(!old.is_empty());
        assert!(s.run("pcb.route.re_route", json!({})).unwrap_err().to_string().contains("select a track"));
        let r = s.run("pcb.route.re_route", json!({"item": old[0]})).unwrap();
        assert_eq!(r["removed"].as_array().unwrap().len(), old.len(), "{r}");
        assert_eq!((r["from"].as_str(), r["to"].as_str()), (Some("R1.2"), Some("R2.1")));
        let new = tracks(&s);
        assert!(!new.is_empty() && new.iter().all(|i| !old.contains(i)));
        // A track touching no pads is refused and left alone, and the selection stays as it was.
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "25mm"], ["15mm", "25mm"]], "width": "0.25mm"})).unwrap();
        let lone = *tracks(&s).last().unwrap();
        let chosen = vec![Sel::Board { board: 0, id: new[0] }];
        s.selection = chosen.clone();
        assert!(s.run("pcb.route.re_route", json!({"item": lone})).unwrap_err().to_string().contains("0 part pads"));
        assert!(tracks(&s).contains(&lone));
        assert_eq!(s.selection, chosen);
        // A failed pcb.route does not leave the run removed from the selection either.
        let lone_sel = vec![Sel::Board { board: 0, id: lone }];
        s.selection = lone_sel.clone();
        let e = s.run("pcb.route.re_route", json!({"item": new[0], "through": ["nowhere"]})).unwrap_err().to_string();
        assert!(e.contains("through"), "{e}");
        assert_eq!(s.selection, lone_sel);
        assert!(tracks(&s).contains(&new[0]));
    }
}
