//! Move each designator on the silkscreen to the first clear spot beside its own part.

use super::{board_mut, silk};
use crate::{Command, Error, params};
use coppercraft_model::geom::to_mm;
use coppercraft_model::pcb::Board;
use coppercraft_model::{Id, part_text};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_DESIGNATORS_TIDY]
}

/// Place the designators of the parts in `only` afresh (else of every part whose designator was not
/// placed by hand). Returns what moved, what found no spot, and warnings of text that lost its box.
pub(super) fn tidy(b: &mut Board, only: Option<&[String]>) -> (Vec<Value>, Vec<String>, Vec<String>) {
    let ids: Option<Vec<Id>> = only.map(|o| b.components.iter().filter(|c| o.iter().any(|x| x.eq_ignore_ascii_case(&c.designator))).map(|c| c.id).collect());
    let done = silk::tidy(b, silk::Ways { only: ids.as_deref(), comments: false, again: true, callouts: false }, || Id(0));
    let name = |part: usize| b.components[part].designator.clone();
    let moved = done.moved.iter().map(|(part, _, r)| json!({"designator": name(*part), "at": [to_mm(r.min.x), to_mm(r.min.y)]})).collect();
    // Comments are never moved here, but `pcb.silk.tidy` can.
    let lost = |t: &(usize, bool)| if t.1 { format!("{} has lost its callout: pcb.silk.tidy finds it a new place", silk::name(b, t)) } else { silk::adrift(&silk::name(b, t)) };
    (moved, done.no_room.iter().map(|(part, _)| name(*part)).collect(), done.adrift.iter().map(lost).collect())
}

cmd!(PCB_DESIGNATORS_TIDY, "pcb.designators.tidy", "Tidy Designators", "Move each component's designator to the best clear spot beside it, up to 3 mm out, reading along the part: level beside a wide one, upwards beside a tall one, and the other way where only that fits. Matching parts in a row or column have theirs on the same side. Designators keep off other parts, pads, holes, other silkscreen and the board edge, and off courtyards and routing where there is room. A designator in a callout box that still works stays there. `pcb.silk.tidy` also moves comments, and finds room elsewhere for text that has none here. `designators` limits it to some parts. Parts with no clear spot are listed and left where they are; so are those placed by hand (`by_hand`), unless `designators` names them. `warnings` lists text that lost its callout box and had to stay.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, designators: Option<Vec<String>> }
        let a: A = params("pcb.designators.tidy", v)?;
        let b = board_mut(s, a.board)?;
        if let Some(d) = &a.designators
            && let Some(x) = d.iter().find(|x| !b.components.iter().any(|c| c.designator.eq_ignore_ascii_case(x)))
        {
            return Err(Error::Refused(format!("no component {x} on the board (update the PCB first)")));
        }
        let by_hand: Vec<String> = b.components.iter().filter(|c| a.designators.is_none() && part_text::by_hand(c, false)).map(|c| c.designator.clone()).collect();
        let (moved, stuck, warnings) = tidy(b, a.designators.as_deref());
        let crowded = silk::crowded(b);
        Ok(json!({"moved": moved, "no_room": stuck, "by_hand": by_hand, "still_crowded": crowded, "warnings": warnings}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    #[test]
    fn a_designator_on_a_neighbour_is_found_and_moved_clear() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["600mil", "2100mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["600mil", "1800mil"], "designator": "R2"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["10mm", "10mm"]})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R2", "at": ["10mm", "12.2mm"]})).unwrap();
        // R1's text right on top of R2.
        s.run("pcb.text.move", json!({"designator": "R1", "at": ["9.5mm", "11.8mm"]})).unwrap();
        let before = super::silk::crowded(&s.project.boards[0]);
        assert!(before.iter().any(|v| v["message"].as_str().unwrap().starts_with("R1 designator overlaps R2")), "{before:?}");
        // Placed by hand, it stays until its part is named.
        let r = s.run("pcb.designators.tidy", json!({})).unwrap();
        assert_eq!(r["by_hand"], json!(["R1"]), "{r}");
        assert!(r["still_crowded"][0].to_string().contains("R1 designator overlaps R2"), "{r}");
        let r = s.run("pcb.designators.tidy", json!({"designators": ["R1"]})).unwrap();
        assert_eq!(r["still_crowded"], json!([]), "{r}");
        assert_eq!(r["no_room"], json!([]), "{r}");
        assert_eq!(s.run("pcb.designators.tidy", json!({})).unwrap()["by_hand"], json!([]), "naming it handed it back");
        assert!(s.run("pcb.designators.tidy", json!({"designators": ["R9"]})).unwrap_err().to_string().contains("R9"));
    }

    #[test]
    fn tidy_keeps_designators_off_routing() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["600mil", "2100mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["10mm", "10mm"]})).unwrap();
        s.run("pcb.designators.tidy", json!({})).unwrap();
        let at = |s: &Session| {
            let c = &s.project.boards[0].components[0];
            let text = |i: &coppercraft_model::pcb::Item| if let coppercraft_model::pcb::Kind::Text(t) = &i.kind { coppercraft_drc::text_box(t, coppercraft_shapes::Place::of(c)) } else { None };
            c.footprint.items.iter().find_map(text).unwrap().into_iter().collect::<coppercraft_model::geom::Rect>()
        };
        let first = at(&s);
        // A track straight through the spot it picked.
        let y = first.centre().y;
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[to_mm_str(first.min.x - 2_000_000), to_mm_str(y)], [to_mm_str(first.max.x + 2_000_000), to_mm_str(y)]], "width": "0.25mm"})).unwrap();
        s.run("pcb.designators.tidy", json!({})).unwrap();
        let after = at(&s);
        assert!(after.min.y > y + 100_000 || after.max.y < y - 100_000, "{first:?} {after:?}");
    }

    /// A part boxed in on all four sides (as the passives round a QFN are): its designator goes
    /// to a corner, along a side or turned, not left on a neighbour.
    #[test]
    fn a_boxed_in_part_still_gets_a_clear_designator() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let at = [("R1", 10.0, 10.0), ("R2", 10.0, 11.5), ("R3", 10.0, 8.5), ("R4", 12.3, 10.0), ("R5", 7.7, 10.0)];
        for (i, (d, _, _)) in at.iter().enumerate() {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{}mil", 600 + 400 * i), "2100mil"], "designator": d})).unwrap();
        }
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        for (d, x, y) in at {
            s.run("pcb.component.place", json!({"board": 0, "designator": d, "at": [format!("{x}mm"), format!("{y}mm")]})).unwrap();
        }
        let r = s.run("pcb.designators.tidy", json!({})).unwrap();
        assert_eq!(r["no_room"], json!([]), "{r}");
        assert_eq!(r["still_crowded"], json!([]), "{r}");
        // And no designator ends up too near another, or near a neighbour's outline.
        let drc = s.run("pcb.drc", json!({})).unwrap();
        let silk: Vec<_> = drc["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "silk_to_silk" && v["message"].as_str().unwrap_or("").contains("Text")).collect();
        assert!(silk.is_empty(), "{silk:?}");
    }

    fn to_mm_str(v: i64) -> String {
        format!("{}mm", v as f64 / 1e6)
    }
}
