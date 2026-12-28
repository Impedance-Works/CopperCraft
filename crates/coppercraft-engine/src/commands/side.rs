//! Moving footprints between the top and bottom of the board, as Altium's L key does while a
//! component is picked up.

use super::{Targets, board_mut, targets};
use crate::{Command, Error, Sel, params};
use coppercraft_model::Id;
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_FLIP]
}

cmd!(PCB_FLIP, "pcb.flip", "Flip to Other Side", "Move components (`items`, or the selection) to the other side of the board: a top footprint goes to the bottom, mirrored, with its pads on the bottom copper and its silkscreen on the bottom silkscreen layer, and back again. Other selected objects are left alone.", edits: true,
    example: json!({"items": [{"in": "board", "board": 0, "id": 40}]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] t: Targets }
        let a: A = params("pcb.flip", v)?;
        let mut flipped = vec![];
        for sel in targets(s, a.t)? {
            let Sel::Board { board, id } = sel else { continue };
            if let Some(c) = board_mut(s, board)?.components.iter_mut().find(|c| c.id == Id(id)) {
                c.placement.mirror = !c.placement.mirror;
                flipped.push(json!({"designator": c.designator, "bottom": c.placement.mirror}));
            }
        }
        if flipped.is_empty() {
            return Err(Error::Refused("nothing to flip: select a component on the board".into()));
        }
        Ok(json!({"flipped": flipped}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_footprint_flips_to_the_bottom_and_back() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        let id = s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": [0, 0]})).unwrap()["id"].clone();
        let items = json!([{"in": "board", "board": 0, "id": id}]);
        assert_eq!(s.run("pcb.flip", json!({"items": items})).unwrap()["flipped"][0]["bottom"], true);
        assert!(s.project.boards[0].components[0].placement.mirror);
        s.run("pcb.flip", json!({"items": items})).unwrap();
        assert!(!s.project.boards[0].components[0].placement.mirror);
        assert!(s.run("pcb.flip", json!({"items": []})).is_err());
    }
}
