//! Changing which net board copper belongs to, as Altium's Net field in Properties.

use super::netedit::net_of;
use super::{Targets, board_mut, targets};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::{Id, pcb};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_SET_NET]
}

cmd!(PCB_SET_NET, "pcb.set_net", "Set Net", "Put free board copper (`items`, or the selection: tracks, arcs, vias, pads, fills, regions) on net `net`, or on no net with `null`. A net the board does not have yet is added. Component pads take their nets from the schematic (Update PCB). A teardrop goes along when all that it joins does, and is removed when only its track, via or pad does.", edits: true,
    example: json!({"items": [{"in": "board", "board": 0, "id": 40}], "net": "GND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] t: Targets, net: Option<String> }
        let a: A = params("pcb.set_net", v)?;
        set_net(s, a.t, a.net)
    });

/// The net called `name`, added if the board does not have it.
pub(super) fn net_named(b: &mut pcb::Board, name: &str) -> pcb::NetId {
    b.net(name).unwrap_or_else(|| {
        b.nets.push(pcb::Net { name: name.into() });
        pcb::NetId(b.nets.len() as u32 - 1)
    })
}

/// Before `items` go on net `net`: put the teardrops that join nothing else on it too, and remove
/// those that also join copper which stays on its net. One that is in `items` itself is left to them.
pub(super) fn take_teardrops(s: &mut Session, items: &[Sel], net: Option<&str>) -> Result<()> {
    let mut ids: BTreeMap<usize, HashSet<Id>> = BTreeMap::new();
    for sel in items {
        if let Sel::Board { board, id } = sel {
            ids.entry(*board).or_default().insert(Id(*id));
        }
    }
    for (board, ids) in ids {
        let b = board_mut(s, board)?;
        let net = net.map(|n| net_named(b, n));
        let moved = b.items.iter().filter(|i| ids.contains(&i.id) && net_of(i) != net).map(|i| i.id).collect();
        let (along, gone): (Vec<_>, Vec<_>) = coppercraft_route::teardrops_of(b, &moved).into_iter().filter(|d| !ids.contains(&d.0)).partition(|d| d.1);
        let is = |of: &[(Id, bool)], id: Id| of.iter().any(|d| d.0 == id);
        b.items.iter_mut().filter(|i| is(&along, i.id)).for_each(|i| i.net = net);
        if !gone.is_empty() {
            b.items.retain(|i| !is(&gone, i.id));
            s.selection.retain(|x| !matches!(x, Sel::Board { board: k, id } if *k == board && is(&gone, Id(*id))));
        }
    }
    Ok(())
}

fn set_net(s: &mut Session, t: Targets, net: Option<String>) -> Result<serde_json::Value> {
    let items = targets(s, t)?;
    take_teardrops(s, &items, net.as_deref())?;
    let mut changed = 0;
    for sel in items {
        let Sel::Board { board, id } = sel else { return Err(Error::Refused("pcb.set_net works on board items; select tracks or vias".into())) };
        let b = board_mut(s, board)?;
        let n = net.as_deref().map(|name| net_named(b, name));
        let Some(item) = b.items.iter_mut().find(|i| i.id == Id(id)) else {
            let what = if b.components.iter().any(|c| c.id == Id(id)) { "is a component; its pads take their nets from the schematic (Update PCB)" } else { "is not on the board" };
            return Err(Error::Refused(format!("item {id} {what}")));
        };
        match &mut item.kind {
            pcb::Kind::Pad(p) => p.net = n,
            pcb::Kind::Pour(p) => p.net = n,
            pcb::Kind::Text(_) => return Err(Error::Refused(format!("item {id} is text, which has no net: remove it from the items, or set a property other than net"))),
            pcb::Kind::Dimension(_) => return Err(Error::Refused(format!("item {id} is a dimension, which has no net: remove it from the items, or set a property other than net"))),
            _ => {}
        }
        item.net = n;
        changed += 1;
    }
    Ok(json!({"changed": changed, "net": net}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_via_and_track_change_net_and_undo() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        let via = s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let tr = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["2mm", 0]], "width": "0.25mm"})).unwrap();
        let ids = [via["id"].as_u64().unwrap(), tr["ids"][0].as_u64().unwrap()];
        let items: Vec<_> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
        s.run("pcb.set_net", json!({"items": items, "net": "VCC"})).unwrap();
        let b = &s.project.boards[0];
        let vcc = b.net("VCC").expect("net added");
        assert!(b.items.iter().all(|i| i.net == Some(vcc)));
        s.run("pcb.set_net", json!({"items": items, "net": null})).unwrap();
        assert!(s.project.boards[0].items.iter().all(|i| i.net.is_none()));
        // design.check says so once for the two, apart from the errors that stop an order.
        let r = s.run("design.check", json!({"board": 0})).unwrap();
        let of = |name: &str| r["checks"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap().clone();
        assert_eq!((of("copper_on_no_net")["count"].clone(), of("copper_on_no_net")["blocking"].clone()), (json!(1), json!(false)));
        assert_eq!(of("courtyards_on_board")["count"], json!(0));
        s.undo();
        assert!(s.project.boards[0].items.iter().all(|i| i.net == Some(vcc)));
    }
}
