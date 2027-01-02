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

    fn label(s: &Session, designator: &str) -> (coppercraft_model::geom::Point, f64, i64) {
        let c = s.project.boards[0].components.iter().find(|c| c.designator == designator).unwrap();
        c.footprint.items.iter().find_map(|i| match &i.kind {
            coppercraft_model::pcb::Kind::Text(t) if t.layer == coppercraft_model::pcb::Layer::TopOverlay && t.text == designator => Some((t.at, t.angle, t.height)),
            _ => None,
        }).unwrap()
    }

    fn set_label(s: &mut Session, designator: &str, at: coppercraft_model::geom::Point) {
        let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == designator).unwrap();
        let t = c.footprint.items.iter_mut().find_map(|i| match &mut i.kind {
            coppercraft_model::pcb::Kind::Text(t) if t.layer == coppercraft_model::pcb::Layer::TopOverlay && t.text == designator => Some(t),
            _ => None,
        }).unwrap();
        t.at = at;
    }

    fn crowded(s: &Session, designator: &str) -> bool {
        super::silk::crowded(&s.project.boards[0]).iter().any(|v| v["designator"].as_str() == Some(designator))
    }

    fn drag_part(s: &mut Session, designator: &str, dx: i64, dy: i64) {
        let id = s.project.boards[0].components.iter().find(|c| c.designator == designator).unwrap().id.0;
        s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": dx, "dy": dy})).unwrap();
    }

    /// The drag that puts the start of `designator`'s label on the middle of `other`.
    fn onto(s: &Session, designator: &str, other: &str) -> (i64, i64) {
        let of = |d: &str| s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap();
        let text = of(designator).placement.xf().apply(label(s, designator).0);
        let d = of(other).placement.at - text;
        (d.x, d.y)
    }

    /// Two parts far enough apart that both designators are clear.
    fn apart() -> Session {
        let mut s = two_parts();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R2", "at": ["20mm", "10mm"]})).unwrap();
        assert!(!crowded(&s, "R1") && !crowded(&s, "R2"), "{:?}", super::silk::crowded(&s.project.boards[0]));
        s
    }

    fn two_parts() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["600mil", "2100mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["600mil", "1800mil"], "designator": "R2"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["10mm", "10mm"]})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R2", "at": ["10mm", "12.2mm"]})).unwrap();
        s
    }

    #[test]
    fn a_dragged_part_sets_its_newly_crowded_designator_clear_in_the_same_step() {
        let mut s = apart();
        let before = label(&s, "R1");
        let part = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().placement.at;
        let (dx, dy) = onto(&s, "R1", "R2");
        drag_part(&mut s, "R1", dx, dy);
        assert!(!crowded(&s, "R1"), "{:?}", super::silk::crowded(&s.project.boards[0]));
        let after = label(&s, "R1");
        assert_ne!(after.0, before.0, "the label moved relative to its part");
        assert_eq!((after.1, after.2), (before.1, before.2), "size and reading direction stay");
        s.undo();
        assert_eq!(s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().placement.at, part);
        assert_eq!(label(&s, "R1"), before);
    }

    #[test]
    fn a_designator_already_crowded_before_the_drag_stays() {
        let mut s = two_parts();
        set_label(&mut s, "R1", coppercraft_model::geom::pt(coppercraft_model::geom::mm(-0.5), coppercraft_model::geom::mm(1.8)));
        set_label(&mut s, "R2", coppercraft_model::geom::pt(coppercraft_model::geom::mm(-0.5), coppercraft_model::geom::mm(-1.8)));
        assert!(crowded(&s, "R1") && crowded(&s, "R2"));
        let (one, two) = (label(&s, "R1"), label(&s, "R2"));
        drag_part(&mut s, "R1", 50_000, 0);
        assert_eq!(label(&s, "R1"), one, "one part alone");
        assert!(crowded(&s, "R1"));
        drag_part(&mut s, "R1", -50_000, 0);
        let items: Vec<_> = s.project.boards[0].components.iter().map(|c| json!({"in": "board", "board": 0, "id": c.id.0})).collect();
        s.run("pcb.drag", json!({"items": items, "dx": "1mm", "dy": 0})).unwrap();
        assert_eq!((label(&s, "R1"), label(&s, "R2")), (one, two), "a group dragged together");
    }

    #[test]
    fn a_designator_placed_by_hand_is_left_where_it_is() {
        let mut s = apart();
        let at = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().placement.xf().apply(label(&s, "R1").0);
        s.run("pcb.text.move", json!({"board": 0, "designator": "R1", "at": [at.x, at.y]})).unwrap();
        let before = label(&s, "R1");
        let (dx, dy) = onto(&s, "R1", "R2");
        drag_part(&mut s, "R1", dx, dy);
        assert_eq!(label(&s, "R1"), before);
        assert!(crowded(&s, "R1"));
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        assert_eq!(label(&s, "R1"), before);
    }

    #[test]
    fn a_crowded_designator_with_no_free_spot_stays_where_it_is() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["600mil", "2100mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("pcb.outline.rect", json!({"a": ["9.6mm", "9.6mm"], "b": ["10.4mm", "10.4mm"]})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["10mm", "10mm"]})).unwrap();
        set_label(&mut s, "R1", coppercraft_model::geom::pt(coppercraft_model::geom::mm(-0.5), coppercraft_model::geom::mm(-0.5)));
        assert!(crowded(&s, "R1"));
        let before = label(&s, "R1");
        let id = s.project.boards[0].components[0].id;
        super::silk::clear_crowded(&mut s.project.boards[0], &[id]);
        assert_eq!(label(&s, "R1"), before);
        assert!(crowded(&s, "R1"));
    }

    /// The quick look round a text finds what the look at the whole board finds.
    #[test]
    fn the_look_round_a_text_agrees_with_the_look_at_the_board() {
        let mut s = two_parts();
        let id = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id;
        let (mut crowded_at, mut clear_at) = (0, 0);
        for x in -12..=12 {
            for y in -12..=12 {
                set_label(&mut s, "R1", coppercraft_model::geom::pt(x * 350_000, y * 350_000));
                let near = !super::silk::crowded_among(&s.project.boards[0], &[id]).is_empty();
                assert_eq!(near, crowded(&s, "R1"), "label at {x}, {y}");
                *if near { &mut crowded_at } else { &mut clear_at } += 1;
            }
        }
        assert!(crowded_at > 0 && clear_at > 0);
    }

    #[test]
    fn dragging_one_part_leaves_another_parts_designator_alone() {
        let mut s = two_parts();
        set_label(&mut s, "R2", coppercraft_model::geom::pt(coppercraft_model::geom::mm(-0.5), coppercraft_model::geom::mm(-1.8)));
        assert!(crowded(&s, "R2"));
        let before = label(&s, "R2");
        drag_part(&mut s, "R1", 50_000, 0);
        assert_eq!(label(&s, "R2"), before);
    }

    #[test]
    fn a_new_part_waiting_off_the_board_has_its_designator_set_clear() {
        let mut s = two_parts();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["40mm", "10mm"]})).unwrap();
        set_label(&mut s, "R1", coppercraft_model::geom::pt(coppercraft_model::geom::mm(-0.5), coppercraft_model::geom::mm(-0.5)));
        assert!(crowded(&s, "R1"));
        let id = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id;
        super::silk::clear_crowded(&mut s.project.boards[0], &[id]);
        assert!(!crowded(&s, "R1"));
    }

    #[test]
    fn a_dragged_designator_on_a_far_mask_opening_is_set_clear() {
        let mm = coppercraft_model::geom::mm;
        let mut s = apart();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "25mm"]})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R2", "at": ["35mm", "10mm"]})).unwrap();
        let pad = s.run("pcb.place.pad", json!({"board": 0, "at": ["25mm", "15mm"], "size": ["1mm", "1mm"]})).unwrap()["id"].as_u64().unwrap();
        s.run("pcb.items.set", json!({"items": [{"in": "board", "board": 0, "id": pad}], "mask_expansion": "5mm"})).unwrap();
        assert!(!crowded(&s, "R1") && !crowded(&s, "R2"));
        let before = label(&s, "R1");
        let from = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().placement.xf().apply(before.0);
        drag_part(&mut s, "R1", mm(25.0) - from.x, mm(9.0) - from.y);
        assert!(!crowded(&s, "R1"), "{:?}", super::silk::crowded(&s.project.boards[0]));
        assert_ne!(label(&s, "R1"), before);
    }

    #[test]
    fn update_pcb_clears_a_new_parts_crowded_designator_and_preview_leaves_it_alone() {
        use coppercraft_model::pcb::Kind;
        let mut s = crate::session();
        let mut p = s.library.get("RES-0603").unwrap().clone();
        p.id = "CROWDED".into();
        for i in &mut p.footprint.items {
            if let Kind::Text(t) = &mut i.kind {
                t.at = coppercraft_model::geom::pt(0, 0);
            }
        }
        s.library.parts.push(p);
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "CROWDED", "at": ["600mil", "2100mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        let before = s.project.clone();
        let steps = s.history().0.len();
        let preview = s.run("pcb.update_from_schematic", json!({"preview": true})).unwrap();
        assert!(preview["changes"].as_array().unwrap().iter().any(|c| c["kind"] == "add_component" && c["object"] == "R1"), "{preview}");
        assert!(s.project == before && s.history().0.len() == steps, "preview changes nothing");
        let bad = s.run("pcb.update_from_schematic", json!({"leave_out": ["not_a_change"]})).unwrap_err().to_string();
        assert!(bad.contains("not_a_change"), "{bad}");
        assert!(s.project == before && s.history().0.len() == steps, "a refused update changes nothing");
        let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(r["added"], json!(["R1"]), "{r}");
        assert!(!crowded(&s, "R1"), "{:?}", super::silk::crowded(&s.project.boards[0]));
        let t = label(&s, "R1");
        assert_ne!(t.0, coppercraft_model::geom::pt(0, 0), "the designator was moved off its pads");
        s.undo();
        assert!(s.project.boards[0].components.is_empty(), "undo removes the new part");
        s.redo();
        assert_eq!(label(&s, "R1"), t, "redo puts the cleared designator back");
    }

    #[test]
    fn update_pcb_leaves_an_existing_crowded_designator_where_it_is() {
        let mm = coppercraft_model::geom::mm;
        let mut s = two_parts();
        set_label(&mut s, "R1", coppercraft_model::geom::pt(mm(-0.5), mm(1.8)));
        assert!(crowded(&s, "R1"));
        let before = label(&s, "R1");
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2100mil"], "designator": "R3"})).unwrap();
        let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(r["added"], json!(["R3"]), "{r}");
        assert_eq!(label(&s, "R1"), before);
        assert!(crowded(&s, "R1"));
    }

    #[test]
    fn a_turned_and_mirrored_part_keeps_its_designators_reading_and_size_clear() {
        let mut s = apart();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R2", "at": ["20mm", "10mm"], "bottom": true})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["10mm", "10mm"], "rotation": 90, "bottom": true})).unwrap();
        assert!(!crowded(&s, "R1") && !crowded(&s, "R2"));
        let before = label(&s, "R1");
        let (dx, dy) = onto(&s, "R1", "R2");
        drag_part(&mut s, "R1", dx, dy);
        assert!(!crowded(&s, "R1"), "{:?}", super::silk::crowded(&s.project.boards[0]));
        let after = label(&s, "R1");
        assert_ne!(after.0, before.0, "the label moved relative to its part");
        assert_eq!((after.1, after.2), (before.1, before.2), "size and reading direction stay");
        s.undo();
        assert_eq!(label(&s, "R1"), before);
    }

    #[test]
    fn a_drag_preview_sets_the_designator_clear_without_changing_the_session() {
        let mut s = apart();
        let before = label(&s, "R1");
        let project = s.project.clone();
        let id = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id.0;
        let (dx, dy) = onto(&s, "R1", "R2");
        let params = json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": dx, "dy": dy});
        let (during, _) = s.preview_with_result("pcb.drag", params.clone()).unwrap();
        assert!(!super::silk::crowded(&during.boards[0]).iter().any(|v| v["designator"] == "R1"));
        assert!(s.project == project && label(&s, "R1") == before, "cancel leaves the design as it was");
        s.run("pcb.drag", params).unwrap();
        let after = label(&s, "R1");
        assert!(!crowded(&s, "R1") && after != before);
        s.undo();
        assert_eq!(label(&s, "R1"), before);
        s.redo();
        assert_eq!(label(&s, "R1"), after);
    }

    #[test]
    fn a_part_dragged_from_the_selection_sets_its_designator_clear() {
        let mut s = apart();
        let id = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id.0;
        s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
        let before = label(&s, "R1");
        let (dx, dy) = onto(&s, "R1", "R2");
        s.run("pcb.drag", json!({"dx": dx, "dy": dy})).unwrap();
        assert!(!crowded(&s, "R1"), "{:?}", super::silk::crowded(&s.project.boards[0]));
        assert_ne!(label(&s, "R1"), before);
    }

    #[test]
    fn a_drag_with_no_items_or_a_missing_item_changes_nothing() {
        let mut s = apart();
        let before = s.project.clone();
        let steps = s.history().0.len();
        let bad = s.run("pcb.drag", json!({"items": [], "dx": 0, "dy": 0})).unwrap_err().to_string();
        assert!(bad.contains("nothing selected"), "{bad}");
        assert!(s.project == before && s.history().0.len() == steps, "nothing changed");
        let bad = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": 9_999_999}], "dx": 100, "dy": 0})).unwrap_err().to_string();
        assert!(bad.contains("9999999"), "{bad}");
        assert!(s.project == before && s.history().0.len() == steps, "nothing changed");
    }

    #[test]
    fn a_clear_or_locked_designator_is_left_alone() {
        let mm = coppercraft_model::geom::mm;
        let mut s = apart();
        let id = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id;
        let before = label(&s, "R1");
        super::silk::clear_crowded(&mut s.project.boards[0], &[id, coppercraft_model::Id(9_999_999)]);
        assert_eq!(label(&s, "R1"), before);
        set_label(&mut s, "R1", coppercraft_model::geom::pt(mm(-0.5), mm(-0.5)));
        assert!(crowded(&s, "R1"));
        s.run("pcb.lock", json!({"board": 0, "designators": ["R1"]})).unwrap();
        let locked = label(&s, "R1");
        super::silk::clear_crowded(&mut s.project.boards[0], &[id]);
        assert_eq!(label(&s, "R1"), locked);
        assert!(crowded(&s, "R1"));
    }
}
