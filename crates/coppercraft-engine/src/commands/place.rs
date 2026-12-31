//! Placing on a board without a schematic: a library part's footprint goes straight onto the
//! board, as Altium's Components panel does in a PCB document.

use super::{P, board_mut};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::geom::BoardPlacement;
use coppercraft_model::pcb;
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_PLACE_FOOTPRINT]
}

cmd!(PCB_PLACE_FOOTPRINT, "pcb.place.footprint", "Footprint", "Put a library part's footprint on a board at `at`, with no schematic part behind it. The designator defaults to the part's prefix and `?`; give one that is not empty to name it. Update PCB from the schematic removes footprints the schematic does not have.", edits: true,
    example: json!({"board": 0, "part": "RES-0603", "at": ["10mm", "5mm"], "rotation": 90, "bottom": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, part: String, at: P, #[serde(default)] rotation: f64, #[serde(default)] bottom: bool, designator: Option<String> }
        let a: A = params("pcb.place.footprint", v)?;
        place(s, a.board, &a.part, BoardPlacement { at: a.at.pt(), rotation: a.rotation, mirror: a.bottom }, a.designator)
    });

fn place(s: &mut Session, board: usize, part: &str, placement: BoardPlacement, designator: Option<String>) -> Result<serde_json::Value> {
    let part = s.library.get(part).cloned().ok_or_else(|| Error::Refused(format!("no part `{part}` in the library (try library.search)")))?;
    if designator.as_deref().is_some_and(|d| d.trim().is_empty()) {
        return Err(Error::Refused("a footprint needs a designator, such as \"R1\", or leave it out for the part's prefix with ?".into()));
    }
    let designator = designator.unwrap_or_else(|| format!("{}?", part.prefix));
    let id = s.project.new_id();
    let mut fp = part.footprint.clone();
    s.project.own_items(&mut fp);
    let b = board_mut(s, board)?;
    super::stackup::onto_board(&mut fp, b)?;
    coppercraft_parts::label::name_texts(&mut fp, &designator, &placement.xf());
    let mut params = part.params.clone();
    let value = part.default_value();
    if !value.is_empty() && !params.iter().any(|p| p.name.eq_ignore_ascii_case("Value")) { params.push(coppercraft_model::Param { name: "Value".into(), value }) }
    b.components.push(pcb::Component { part: Default::default(), id, origin: None, designator: designator.clone(), placement, footprint: fp, params, unique_id: String::new(), locked: false }.into());
    Ok(json!({"id": id.0, "designator": designator, "footprint": part.footprint.name}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn library_parts_get_a_default_value_but_passives_stay_flagged() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "USB-C-16P", "at": ["5mm", "5mm"], "designator": "J1"})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["15mm", "5mm"], "designator": "R1"})).unwrap();
        // A passive whose Value was cleared stays flagged: no default is invented for it.
        s.project.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap().params.retain(|p| !p.name.eq_ignore_ascii_case("Value"));
        let v = s.run("design.check", json!({})).unwrap();
        let value = v["checks"].as_array().unwrap().iter().find(|c| c["name"] == "value").unwrap();
        let text = value["details"].to_string();
        assert!(!text.contains("J1"), "{text}");
        assert!(text.contains("R1"), "{text}");
    }

    #[test]
    fn a_footprint_goes_on_the_board_alone() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        let r = s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["10mm", "5mm"], "rotation": 90})).unwrap();
        assert_eq!(r["designator"], "R?");
        let b = &s.project.boards[0];
        assert_eq!(b.components.len(), 1);
        assert_eq!(b.components[0].placement.at, coppercraft_model::geom::pt(10_000_000, 5_000_000));
        assert!(b.components[0].footprint.items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_))));
        assert!(s.project.sheets.iter().all(|sh| sh.items.is_empty()));
        assert!(s.run("pcb.place.footprint", json!({"part": "NOPE", "at": [0, 0]})).is_err());
        s.undo();
        assert!(s.project.boards[0].components.is_empty());
    }
}
