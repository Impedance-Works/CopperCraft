//! Changing which net board copper belongs to, as Altium's Net field in Properties.

use super::{Targets, board_mut, targets};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::{Id, pcb};
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_SET_NET]
}

cmd!(PCB_SET_NET, "pcb.set_net", "Set Net", "Put free board copper (`items`, or the selection: tracks, arcs, vias, pads, fills, regions) on net `net`, or on no net with `null`. A net the board does not have yet is added. Component pads take their nets from the schematic (Update PCB).", edits: true,
    example: json!({"items": [{"in": "board", "board": 0, "id": 40}], "net": "GND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] t: Targets, net: Option<String> }
        let a: A = params("pcb.set_net", v)?;
        set_net(s, a.t, a.net)
    });

fn set_net(s: &mut Session, t: Targets, net: Option<String>) -> Result<serde_json::Value> {
    let items = targets(s, t)?;
    let mut changed = 0;
    for sel in items {
        let Sel::Board { board, id } = sel else { return Err(Error::Refused("pcb.set_net works on board items; select tracks or vias".into())) };
        let b = board_mut(s, board)?;
        let n = match &net {
            None => None,
            Some(name) => Some(match b.net(name) {
                Some(n) => n,
                None => {
                    b.nets.push(pcb::Net { name: name.clone() });
                    pcb::NetId(b.nets.len() as u32 - 1)
                }
            }),
        };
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
