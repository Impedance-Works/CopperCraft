use super::*;

fn pad(s: &Session, n: &str) -> pcb::Pad {
    pads(&s.editing[0].footprint).find(|p| p.name == n).unwrap().clone()
}

#[test]
fn a_surface_pad_goes_on_the_side_asked_for_and_never_on_every_layer() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "SIDES"})).unwrap();
    s.run("part.pad.add", json!({"part": "SIDES", "at": [0, 0], "size": ["1mm", "1mm"], "layer": "bottom"})).unwrap();
    s.run("part.pad.array", json!({"part": "SIDES", "at": ["3mm", 0], "count": 2, "pitch": ["2mm", 0], "size": ["1mm", "1mm"], "hole": "0.5mm", "layer": "bottom"})).unwrap();
    let layers = |s: &Session| pads(&s.editing[0].footprint).map(|p| p.layer).collect::<Vec<_>>();
    let before = [pcb::Layer::Copper(1), pcb::Layer::MultiLayer, pcb::Layer::MultiLayer];
    assert_eq!(layers(&s), before, "a hole goes through every layer whatever is asked");
    let e = s.run("part.pad.add", json!({"part": "SIDES", "at": ["9mm", 0], "size": ["1mm", "1mm"], "layer": "multilayer"})).unwrap_err().to_string();
    assert!(e.contains("has no hole"), "{e}");
    let e = s.run("part.pad.set", json!({"part": "SIDES", "pad": "1", "layer": "multilayer"})).unwrap_err().to_string();
    assert!(e.contains("has no hole"), "{e}");
    assert_eq!(layers(&s), before);
    s.run("part.pad.set", json!({"part": "SIDES", "pad": "1", "layer": "top"})).unwrap();
    assert_eq!(layers(&s)[0], pcb::Layer::Copper(0));
}

#[test]
fn pad_stacks_take_expansions_slots_corners_and_a_bottom_side() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "STACK"})).unwrap();
    s.run("part.pad.add", json!({"part": "STACK", "at": [0, 0], "size": ["1mm", "0.6mm"], "corner": 50, "mask": "0.05mm", "paste": "-0.02mm"})).unwrap();
    s.run("part.pad.add", json!({"part": "STACK", "at": ["3mm", 0], "size": ["3mm", "1.6mm"], "hole": "0.8mm", "slot": "2mm", "bottom_size": ["2.2mm", "1.6mm"], "bottom_shape": "rect"})).unwrap();
    let p1 = pad(&s, "1");
    assert_eq!((p1.shape, p1.expansion.mask, p1.expansion.paste), (pcb::PadShape::RoundRect(50), Some(mm(0.05)), Some(-mm(0.02))));
    let p2 = pad(&s, "2");
    assert_eq!(p2.hole.as_ref().unwrap().slot, Some(mm(2.0)));
    assert_eq!(p2.bottom, Some((pcb::PadShape::Rect, pt(mm(2.2), mm(1.6)))));
    // Moving a pad keeps its stack; "rule" hands the mask back to the board rules.
    s.run("part.pad.set", json!({"part": "STACK", "pad": "1", "at": ["0.1mm", 0], "mask": "rule"})).unwrap();
    let p1 = pad(&s, "1");
    assert_eq!((p1.shape, p1.expansion.mask, p1.expansion.paste), (pcb::PadShape::RoundRect(50), None, Some(-mm(0.02))));
    s.run("part.pad.set", json!({"part": "STACK", "pad": "2", "at": ["3.1mm", 0], "plated": false})).unwrap();
    let p2 = pad(&s, "2");
    assert_eq!((p2.hole.as_ref().unwrap().slot, p2.hole.as_ref().unwrap().plated, p2.bottom.is_some()), (Some(mm(2.0)), false, true));
    // Refusals name the pad and the fix, and change nothing.
    let before = s.editing[0].footprint.clone();
    for (change, says) in [
        (json!({"pad": "1", "slot": "1mm"}), "pad 1 has no hole"),
        (json!({"pad": "1", "plated": false}), "pad 1 has no hole"),
        (json!({"pad": "1", "bottom_size": ["1mm", "1mm"]}), "pad 1 has no hole"),
        (json!({"pad": "2", "slot": "0.5mm"}), "longer than"),
        (json!({"pad": "2", "plated": true, "slot": "3mm"}), "does not fit"),
        (json!({"pad": "2", "size": ["1.8mm", "1.6mm"]}), "does not fit"),
        (json!({"pad": "2", "bottom_size": ["0.5mm", "1.6mm"]}), "bottom side must be bigger"),
        (json!({"pad": "2", "hole": "1.7mm", "size": ["3mm", "2mm"]}), "bottom side must be bigger"),
        (json!({"pad": "2", "bottom_shape": "star"}), "not a pad shape"),
        (json!({"pad": "1", "mid_size": ["1mm", "1mm"]}), "pad 1 has no hole, so it has no inner layers"),
        (json!({"pad": "2", "mid_size": ["0.5mm", "1.6mm"]}), "inner layers must be bigger"),
        (json!({"pad": "1", "corner": 150}), "from 0 (square) to 100"),
        (json!({"pad": "1", "corner": 50, "shape": "round"}), "roundrect"),
        (json!({"pad": "1", "mask": "lots"}), "\"rule\""),
        (json!({"pad": "1", "paste": "lots"}), "\"rule\""),
    ] {
        let mut p = change.clone();
        p["part"] = json!("STACK");
        let e = s.run("part.pad.set", p).unwrap_err().to_string();
        assert!(e.contains(says), "{change}: {e}");
        assert_eq!(s.editing[0].footprint, before, "{change} changed the footprint");
    }
    // The inner layers take their own size; moving the pad keeps it and [0, 0] drops it.
    s.run("part.pad.set", json!({"part": "STACK", "pad": "2", "mid_size": ["2.2mm", "1.4mm"], "mid_shape": "round"})).unwrap();
    s.run("part.pad.set", json!({"part": "STACK", "pad": "2", "at": ["3mm", 0]})).unwrap();
    assert_eq!((pad(&s, "2").mid, pad(&s, "2").bottom.is_some()), (Some((pcb::PadShape::Round, pt(mm(2.2), mm(1.4)))), true));
    assert!(s.run("part.get", json!({"part": "STACK"})).unwrap().to_string().contains("\"mid\":["), "part.get shows the inner size");
    s.run("part.pad.set", json!({"part": "STACK", "pad": "2", "mid_size": [0, 0]})).unwrap();
    assert_eq!(pad(&s, "2").mid, None);
    // A non-plated slot may fill its pad, and arrays take the stack too.
    s.run("part.pad.set", json!({"part": "STACK", "pad": "2", "bottom_size": [0, 0]})).unwrap();
    s.run("part.pad.set", json!({"part": "STACK", "pad": "2", "slot": "3mm"})).unwrap();
    s.run("part.pad.array", json!({"part": "STACK", "at": [0, "5mm"], "count": 2, "pitch": ["3mm", 0], "size": ["2mm", "1mm"], "start": 3, "mask": "0.1mm"})).unwrap();
    assert_eq!((pad(&s, "3").expansion.mask, pad(&s, "4").expansion.mask), (Some(mm(0.1)), Some(mm(0.1))));
}

#[test]
fn a_change_by_name_reaches_every_pad_of_it_and_one_by_id_only_that_pad() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "SPLIT"})).unwrap();
    s.run("part.pad.array", json!({"part": "SPLIT", "at": [0, 0], "count": 4, "pitch": ["3mm", 0], "size": ["2mm", "1mm"]})).unwrap();
    // Pads 1 to 3 become a thermal pad in three pieces, all named 9.
    for i in s.editing[0].footprint.items.iter_mut().take(3) {
        if let pcb::Kind::Pad(q) = &mut i.kind {
            q.name = "9".into();
        }
    }
    let ids: Vec<u64> = s.editing[0].footprint.items.iter().map(|i| i.id.0).collect();
    let all = |s: &Session| pads(&s.editing[0].footprint).cloned().collect::<Vec<_>>();
    let before = all(&s);
    let r = s.run("part.pad.set", json!({"part": "SPLIT", "pad": "9", "size": ["1.5mm", "1.4mm"], "shape": "round", "hole": "0.5mm", "mask": "0.1mm", "paste": "-0.1mm"})).unwrap();
    assert_eq!(r, json!({"pad": "9", "changed": 3, "shared_with": 2}));
    let r = s.run("part.pads.set", json!({"part": "SPLIT", "pads": ["9", {"pad": "9", "id": ids[0]}], "slot": "0.8mm"})).unwrap();
    assert_eq!(r["changed"], 3, "each pad counts once");
    let now = all(&s);
    for (q, was) in now.iter().zip(&before).take(3) {
        assert_eq!((q.at, q.size, q.shape), (was.at, pt(mm(1.5), mm(1.4)), pcb::PadShape::Round));
        assert_eq!(q.hole.as_ref().map(|h| (h.diameter, h.slot)), Some((mm(0.5), Some(mm(0.8)))));
        assert_eq!((q.expansion.mask, q.expansion.paste), (Some(mm(0.1)), Some(-mm(0.1))));
    }
    assert_eq!(now[3], before[3], "another name stays as it is");

    // A position by the name alone says which ids to choose from, and changes nothing.
    for (id, p) in [
        ("part.pad.set", json!({"part": "SPLIT", "pad": "9", "at": [0, "5mm"], "size": ["3mm", "3mm"]})),
        ("part.pads.set", json!({"part": "SPLIT", "pads": ["4", {"pad": "9", "at": [0, "5mm"]}], "size": ["3mm", "3mm"]})),
    ] {
        let e = s.run(id, p).unwrap_err().to_string();
        assert!(e.contains("3 pads named 9") && e.contains(&format!("\"id\": {}", ids[0])) && e.contains(&ids[2].to_string()), "{e}");
        assert_eq!(all(&s), now);
    }
    s.run("part.pad.set", json!({"part": "SPLIT", "pad": "9", "id": ids[1], "at": [0, "5mm"], "mask": "rule"})).unwrap();
    s.run("part.pads.set", json!({"part": "SPLIT", "pads": [{"pad": "9", "id": ids[2], "at": [0, "7mm"]}, {"pad": "9", "id": ids[0], "at": [0, "9mm"]}]})).unwrap();
    let moved = all(&s);
    assert_eq!(moved.iter().map(|q| q.at).collect::<Vec<_>>(), [pt(0, mm(9.0)), pt(0, mm(5.0)), pt(0, mm(7.0)), before[3].at]);
    assert_eq!(moved[..3].iter().map(|q| q.expansion.mask).collect::<Vec<_>>(), [Some(mm(0.1)), None, Some(mm(0.1))], "with an id, every field is for that pad");
    // An id of another pad, or one id for a whole list, is refused.
    assert!(s.run("part.pad.set", json!({"part": "SPLIT", "pad": "9", "id": ids[3], "at": [0, 0]})).unwrap_err().to_string().contains("not a pad named 9"));
    assert!(s.run("part.pads.set", json!({"part": "SPLIT", "pads": ["4", "9"], "id": ids[0], "mask": 0})).unwrap_err().to_string().contains("own object"));
    // One piece that cannot take the change leaves the others alone, and is named.
    s.run("part.pad.add", json!({"part": "SPLIT", "at": [0, 0], "size": ["1mm", "1mm"], "name": "S"})).unwrap();
    if let pcb::Kind::Pad(q) = &mut s.editing[0].footprint.items[4].kind {
        q.name = "9".into();
    }
    let mixed = all(&s);
    let e = s.run("part.pad.set", json!({"part": "SPLIT", "pad": "9", "slot": "0.9mm"})).unwrap_err().to_string();
    assert!(e.contains("has no hole") && e.contains("one of the 4 pads named 9"), "{e}");
    assert_eq!(all(&s), mixed);
    s.run("part.pad.set", json!({"part": "SPLIT", "pad": "9", "name": "EP"})).unwrap();
    assert_eq!(all(&s).iter().filter(|q| q.name == "EP").count(), 4);
}

#[test]
fn a_thermal_pad_changes_alone_by_id_and_keeps_its_vias() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "QFN"})).unwrap();
    s.run("part.pad.add", json!({"part": "QFN", "name": "17", "at": [0, 0], "size": ["3mm", "2mm"]})).unwrap();
    s.run("part.pad.array", json!({"part": "QFN", "start": 1, "at": ["-1mm", 0], "count": 3, "pitch": ["1mm", 0], "size": ["0.5mm", "0.5mm"], "shape": "round", "hole": "0.2mm"})).unwrap();
    for i in &mut s.editing[0].footprint.items {
        if let pcb::Kind::Pad(q) = &mut i.kind {
            q.name = "17".into();
        }
    }
    let before = s.editing[0].footprint.clone();
    let id = |n: usize| before.items[n].id.0;
    let r = s.run("part.pad.set", json!({"part": "QFN", "pad": "17", "id": id(0), "size": ["3.4mm", "2mm"], "shape": "rect", "angle": 90, "paste": "-0.1mm"})).unwrap();
    assert_eq!(r["changed"], 1);
    let now = s.editing[0].footprint.clone();
    assert_eq!((pad(&s, "17").size, pad(&s, "17").angle), (pt(mm(3.4), mm(2.0)), 90.0));
    assert_eq!(now.items[1..], before.items[1..], "the vias stay as they were");
    // One via leaves the group, and a slot by name is refused for the pad with no hole.
    s.run("part.pads.set", json!({"part": "QFN", "pads": [{"pad": "17", "id": id(2), "name": "V"}, {"pad": "17", "id": id(3)}], "hole": "0.3mm"})).unwrap();
    let hole = |s: &Session| pads(&s.editing[0].footprint).map(|q| (q.name.clone(), q.hole.as_ref().map(|h| h.diameter))).collect::<Vec<_>>();
    assert_eq!(hole(&s), [("17", None), ("17", Some(mm(0.2))), ("V", Some(mm(0.3))), ("17", Some(mm(0.3)))].map(|(n, h)| (n.to_string(), h)));
    assert!(s.run("part.pad.set", json!({"part": "QFN", "pad": "17", "slot": "0.4mm"})).unwrap_err().to_string().contains("give an `id`"));
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.editing[0].footprint, now);
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.editing[0].footprint, before);
}

#[test]
fn several_pads_change_in_one_step_or_not_at_all() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "PADS"})).unwrap();
    s.run("part.pad.array", json!({"part": "PADS", "at": [0, 0], "count": 3, "pitch": ["3mm", 0], "size": ["2mm", "1mm"]})).unwrap();
    let before = s.editing[0].footprint.clone();
    let edits = s.edits;
    let out = s.run("part.pads.set", json!({"part": "PADS", "pads": ["1", {"pad": "2", "shape": "round", "name": "9"}], "size": ["1mm", "1mm"], "shape": "octagon", "mask": "0.1mm"})).unwrap();
    assert_eq!((&out["pads"], s.edits), (&json!(["1", "9"]), edits + 1));
    assert_eq!((pad(&s, "1").shape, pad(&s, "9").shape), (pcb::PadShape::Octagon, pcb::PadShape::Round), "a pad's own shape wins");
    for n in ["1", "9"] {
        assert_eq!((pad(&s, n).size, pad(&s, n).expansion.mask), (pt(mm(1.0), mm(1.0)), Some(mm(0.1))));
    }
    assert_eq!(pad(&s, "3").size, pt(mm(2.0), mm(1.0)));
    let got = s.editing[0].footprint.clone();
    for (change, says) in [
        (json!({"pads": ["1", "7"], "size": ["3mm", "3mm"]}), "no pad 7"),
        (json!({"pads": ["1", "3"], "at": [0, 0]}), "own object"),
        (json!({"pads": [], "angle": 90}), "`pads` is empty"),
    ] {
        let mut p = change.clone();
        p["part"] = json!("PADS");
        let e = s.run("part.pads.set", p).unwrap_err().to_string();
        assert!(e.contains(says), "{change}: {e}");
        assert_eq!(s.editing[0].footprint, got, "{change} changed a pad");
    }
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.editing[0].footprint, before);
}

#[test]
fn two_pads_can_swap_names_in_one_step() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "SWAP"})).unwrap();
    s.run("part.pad.array", json!({"part": "SWAP", "at": [0, 0], "count": 2, "pitch": ["3mm", 0], "size": ["2mm", "1mm"]})).unwrap();
    let (one, two) = (pad(&s, "1").at, pad(&s, "2").at);
    let out = s.run("part.pads.set", json!({"part": "SWAP", "pads": [{"pad": "1", "name": "2"}, {"pad": "2", "name": "1"}]})).unwrap();
    assert_eq!((&out["pads"], &out["changed"]), (&json!(["2", "1"]), &json!(2)));
    assert_eq!((pad(&s, "1").at, pad(&s, "2").at), (two, one));
}

#[test]
fn a_slot_runs_along_the_pads_x_axis_and_the_drill_across_y() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "SLOTS"})).unwrap();
    // Y is longer, but the slot runs along X: it does not fit across the 1 mm X size.
    let e = s.run("part.pad.add", json!({"part": "SLOTS", "at": [0, 0], "size": ["1mm", "3mm"], "hole": "0.6mm", "slot": "2mm"})).unwrap_err().to_string();
    assert!(e.contains("does not fit") && e.contains("X"), "{e}");
    // X is longer, but the drill is across Y and does not fit its 0.6 mm size.
    let e = s.run("part.pad.add", json!({"part": "SLOTS", "at": [0, 0], "size": ["3mm", "0.6mm"], "hole": "0.8mm", "slot": "2mm"})).unwrap_err().to_string();
    assert!(e.contains("does not fit") && e.contains("Y"), "{e}");
    s.run("part.pad.add", json!({"part": "SLOTS", "at": [0, 0], "size": ["2.2mm", "0.9mm"], "hole": "0.6mm", "slot": "2mm"})).unwrap();
    // The inner layers and bottom side are checked as they really are: by their own X and Y sizes.
    let e = s.run("part.pad.set", json!({"part": "SLOTS", "pad": "1", "bottom_size": ["1.5mm", "2mm"]})).unwrap_err().to_string();
    assert!(e.contains("bottom side must be bigger") && e.contains("X"), "{e}");
    let e = s.run("part.pad.set", json!({"part": "SLOTS", "pad": "1", "mid_size": ["3mm", "0.5mm"]})).unwrap_err().to_string();
    assert!(e.contains("inner layers must be bigger") && e.contains("Y"), "{e}");
    s.run("part.pad.set", json!({"part": "SLOTS", "pad": "1", "bottom_size": ["2.2mm", "1mm"], "mid_size": ["2.2mm", "1mm"]})).unwrap();
    // And adding a pad whose slot or drill does not fit its bottom side is refused too.
    let e = s.run("part.pad.add", json!({"part": "SLOTS", "at": ["5mm", 0], "size": ["2.2mm", "0.9mm"], "hole": "0.6mm", "slot": "2mm", "bottom_size": ["1.5mm", "2mm"]})).unwrap_err().to_string();
    assert!(e.contains("bottom side must be bigger") && e.contains("X"), "{e}");
}

#[test]
fn a_non_plated_hole_may_be_exactly_as_big_as_its_pad() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "HUGE"})).unwrap();
    // A non-plated round hole equal to the pad is allowed, whether added or made non-plated.
    s.run("part.pad.add", json!({"part": "HUGE", "at": [0, 0], "size": ["1mm", "0.8mm"], "hole": "0.8mm", "plated": false})).unwrap();
    s.run("part.pad.add", json!({"part": "HUGE", "at": ["2mm", 0], "size": ["1mm", "0.8mm"], "hole": "0.6mm"})).unwrap();
    s.run("part.pad.set", json!({"part": "HUGE", "pad": "2", "hole": "0.8mm", "plated": false})).unwrap();
    // A plated hole needs a ring: equal to either side is refused.
    let e = s.run("part.pad.set", json!({"part": "HUGE", "pad": "2", "plated": true})).unwrap_err().to_string();
    assert!(e.contains("does not fit") && e.contains("ring") && e.contains("Y"), "{e}");
    let e = s.run("part.pad.set", json!({"part": "HUGE", "pad": "2", "size": ["0.8mm", "1mm"], "plated": true})).unwrap_err().to_string();
    assert!(e.contains("does not fit") && e.contains("ring") && e.contains("X"), "{e}");
    // A non-plated slot may fill its pad exactly; plated it needs a ring.
    s.run("part.pad.add", json!({"part": "HUGE", "at": ["4mm", 0], "size": ["2mm", "1mm"], "hole": "0.5mm", "slot": "2mm", "plated": false})).unwrap();
    let e = s.run("part.pad.set", json!({"part": "HUGE", "pad": "3", "plated": true})).unwrap_err().to_string();
    assert!(e.contains("does not fit") && e.contains("ring") && e.contains("X"), "{e}");
    // Bigger than the pad is refused for both.
    for plated in [true, false] {
        let e = s.run("part.pad.add", json!({"part": "HUGE", "at": ["6mm", 0], "size": ["1mm", "1mm"], "hole": "1.1mm", "plated": plated})).unwrap_err().to_string();
        assert!(e.contains("does not fit"), "{e}");
    }
}

#[test]
fn pads_can_share_a_name_and_say_how_many_others_do() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "TABS"})).unwrap();
    let add = |s: &mut Session, name: &str, x: i64| s.run("part.pad.add", json!({"part": "TABS", "name": name, "at": [x, 0], "size": ["1mm", "1mm"]})).unwrap();
    let first = add(&mut s, "SH", 0);
    assert_eq!(first["shared_with"], 0);
    assert_eq!(add(&mut s, "SH", 2_000_000)["shared_with"], 1);
    assert_eq!(add(&mut s, "SH", 4_000_000)["shared_with"], 2);
    let id = first["id"].as_u64().unwrap();
    // A pad can be renamed to a name others have, and the result says how many others share it.
    add(&mut s, "2", 6_000_000);
    let r = s.run("part.pad.set", json!({"part": "TABS", "pad": "2", "name": "SH"})).unwrap();
    assert_eq!(r, json!({"pad": "SH", "changed": 1, "shared_with": 3}));
    // Changing one of them by id alone changes that one and still reports the sharing.
    let r = s.run("part.pad.set", json!({"part": "TABS", "pad": "SH", "id": id, "size": ["2mm", "1mm"]})).unwrap();
    assert_eq!((r["changed"].as_u64(), r["shared_with"].as_u64()), (Some(1), Some(3)));
    let sizes: Vec<_> = pads(&s.editing[0].footprint).map(|p| p.size.x).collect();
    assert_eq!(sizes, [2_000_000, 1_000_000, 1_000_000, 1_000_000]);
    // part.pad.array still refuses a number another pad already has.
    s.run("part.pad.array", json!({"part": "TABS", "at": [0, "4mm"], "count": 2, "pitch": ["2mm", 0], "start": 1, "size": ["1mm", "1mm"]})).unwrap();
    let e = s.run("part.pad.array", json!({"part": "TABS", "at": [0, "6mm"], "count": 1, "pitch": ["2mm", 0], "start": 1, "size": ["1mm", "1mm"]})).unwrap_err().to_string();
    assert!(e.contains("already has pad 1"), "{e}");
}

#[test]
fn several_pins_change_in_one_step_or_not_at_all() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "BULK"})).unwrap();
    for n in 1..=4 {
        s.run("part.pin.add", json!({"part": "BULK", "at": ["-300mil", format!("{}mil", -100 * n)], "side": "left"})).unwrap();
    }
    let edits = s.edits;
    let out = s.run("part.pins.set", json!({"part": "BULK", "pins": ["1", "2", {"pin": "3", "name": "EN", "type": "in"}, {"pin": "4", "number": "9"}], "type": "power", "length": "100mil", "hidden": true})).unwrap();
    assert_eq!(out["pins"], json!(["1", "2", "3", "9"]));
    assert_eq!(s.edits, edits + 1, "one undo step");
    let pins = |s: &Session| s.editing[0].symbol.pins.iter().map(|p| (p.number.clone(), p.name.clone(), coppercraft_parts::pin_type_name(p.electrical), p.length, p.hidden, p.hot())).collect::<Vec<_>>();
    let got = pins(&s);
    assert!(got.iter().all(|p| p.3 == mm(2.54) && p.4), "{got:?}");
    assert_eq!(got.iter().map(|p| p.2).collect::<Vec<_>>(), ["power", "power", "in", "power"], "a pin's own type wins");
    assert_eq!((got[2].1.as_str(), got[3].0.as_str()), ("EN", "9"));
    assert_eq!(got[0].5, pt(-mm(7.62), -mm(2.54)), "the electrical end stays where it was");
    // One bad pin leaves every pin as it was, and the refusal names the fix.
    for (change, says) in [
        (json!({"pins": ["1", "7"], "type": "in"}), "no matching pin 7"),
        (json!({"pins": ["1", {"pin": "2", "number": "9"}], "type": "in"}), "already has pin 9"),
        (json!({"pins": ["1", "2"], "number": "5"}), "put it in that pin's own object"),
        (json!({"pins": ["1", "2"], "length": 0}), "more than 0"),
        (json!({"pins": [], "type": "in"}), "`pins` is empty"),
    ] {
        let mut p = change.clone();
        p["part"] = json!("BULK");
        let e = s.run("part.pins.set", p).unwrap_err().to_string();
        assert!(e.contains(says), "{change}: {e}");
        assert_eq!(pins(&s), got, "{change} changed a pin");
    }
    s.run("edit.undo", json!({})).unwrap();
    assert!(pins(&s).iter().all(|p| p.2 == "passive" && !p.4), "undo takes every pin back");
}

#[test]
fn footprint_text_fills_regions_and_keepouts_are_drawn() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "FP"})).unwrap();
    let add = |s: &mut Session, v: Value| s.run("part.graphic.add", v);
    add(&mut s, json!({"part": "FP", "shape": "text", "at": [0, "2mm"], "text": "+"})).unwrap();
    add(&mut s, json!({"part": "FP", "shape": "fill", "a": ["1mm", "1mm"], "b": [0, 0]})).unwrap();
    add(&mut s, json!({"part": "FP", "shape": "region", "points": [[0, 0], ["1mm", 0], [0, "1mm"]]})).unwrap();
    add(&mut s, json!({"part": "FP", "shape": "keepout", "points": [[0, 0], ["2mm", 0], ["2mm", "2mm"], [0, "2mm"]]})).unwrap();
    add(&mut s, json!({"part": "FP", "shape": "line", "points": [[0, 0], ["1mm", 0], ["1mm", "1mm"]]})).unwrap();
    let items = &s.editing[0].footprint.items;
    assert!(matches!(&items[0].kind, pcb::Kind::Text(t) if t.layer == pcb::Layer::TopOverlay && t.height == mm(1.0) && t.text == "+"));
    assert!(matches!(&items[1].kind, pcb::Kind::Fill { layer: pcb::Layer::Copper(0), a, b, .. } if *a == pt(0, 0) && *b == pt(mm(1.0), mm(1.0))));
    assert!(matches!(&items[2].kind, pcb::Kind::Region { layer: pcb::Layer::Copper(0), kind: pcb::RegionKind::Copper, .. }));
    assert!(matches!(&items[3].kind, pcb::Kind::Region { layer: pcb::Layer::KeepOut, kind: pcb::RegionKind::KeepOut, .. }));
    assert_eq!(items.len(), 6, "a polyline through three points is two lines");
    // Refusals say what to give instead, and change nothing.
    let e = add(&mut s, json!({"part": "FP", "shape": "region", "points": [[0, 0], ["1mm", 0]]})).unwrap_err().to_string();
    assert!(e.contains("three or more"), "{e}");
    let e = add(&mut s, json!({"part": "FP", "shape": "keepout", "layer": "silk", "points": [[0, 0], ["1mm", 0], [0, "1mm"]]})).unwrap_err().to_string();
    assert!(e.contains("keepout goes on top copper"), "{e}");
    assert!(add(&mut s, json!({"part": "FP", "shape": "text", "at": [0, 0]})).is_err());
    assert_eq!(s.editing[0].footprint.items.len(), 6);
}

#[test]
fn symbol_polygons_ellipses_beziers_and_rounded_rectangles_are_drawn() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "SHAPES"})).unwrap();
    let add = |s: &mut Session, v: Value| s.run("part.shape.add", v).map(|r| r["index"].as_u64().unwrap());
    assert_eq!(add(&mut s, json!({"part": "SHAPES", "shape": "polygon", "points": [[0, 0], ["100mil", 0], [0, "100mil"]], "filled": true})).unwrap(), 0);
    add(&mut s, json!({"part": "SHAPES", "shape": "ellipse", "centre": [0, 0], "radius": ["80mil", "40mil"]})).unwrap();
    add(&mut s, json!({"part": "SHAPES", "shape": "bezier", "points": [[0, 0], ["50mil", "50mil"], ["100mil", "50mil"], ["150mil", 0]]})).unwrap();
    add(&mut s, json!({"part": "SHAPES", "shape": "round_rect", "a": [0, 0], "b": ["200mil", "100mil"], "corner": "30mil"})).unwrap();
    add(&mut s, json!({"part": "SHAPES", "shape": "line", "points": [[0, 0], ["100mil", 0], ["100mil", "100mil"]]})).unwrap();
    let shapes = &s.editing[0].symbol.shapes;
    assert!(matches!(&shapes[0], sch::Shape::Polygon { points, filled: true, .. } if points.len() == 3));
    assert!(matches!(&shapes[1], sch::Shape::Ellipse { radius, .. } if *radius == pt(mm(2.032), mm(1.016))));
    assert!(matches!(&shapes[2], sch::Shape::Bezier { points, .. } if points.len() == 4));
    assert!(matches!(&shapes[3], sch::Shape::RoundRect { radius, .. } if *radius == pt(762_000, 762_000)));
    assert!(matches!(&shapes[4], sch::Shape::Polyline { points, .. } if points.len() == 3));
    let e = add(&mut s, json!({"part": "SHAPES", "shape": "bezier", "points": [[0, 0], [1, 1], [2, 2]]})).unwrap_err().to_string();
    assert!(e.contains("4, 7, 10"), "{e}");
    assert!(add(&mut s, json!({"part": "SHAPES", "shape": "polygon", "points": [[0, 0], [1, 1]]})).unwrap_err().to_string().contains("3 or more"));
}

#[test]
fn a_new_part_is_drawn_saved_and_placed() {
    let dir = std::env::temp_dir().join(format!("coppercraft-part-edit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = crate::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
    s.run("part.new", json!({"id": "HDR4", "prefix": "J", "description": "4 pin header"})).unwrap();
    for (i, name) in ["VCC", "SDA", "SCL", "GND"].iter().enumerate() {
        let y = format!("{}mil", 150 - 100 * i as i64);
        s.run("part.pin.add", json!({"part": "HDR4", "at": ["-400mil", y], "angle": 180, "name": name, "type": if i == 0 || i == 3 { "power" } else { "bidir" }})).unwrap();
    }
    s.run("part.shape.add", json!({"part": "HDR4", "shape": "rect", "a": ["-200mil", "250mil"], "b": ["200mil", "-250mil"]})).unwrap();
    s.run("part.shape.add", json!({"part": "HDR4", "shape": "arc", "centre": ["0mil", "0mil"], "radius": "50mil"})).unwrap();
    let r = s.run("part.pad.array", json!({"part": "HDR4", "at": ["0mm", "0mm"], "count": 4, "pitch": ["2.54mm", "0mm"], "size": ["1.7mm", "1.7mm"], "hole": "1mm"})).unwrap();
    assert_eq!(r["pads"], json!(["1", "2", "3", "4"]));
    s.run("part.pad.set", json!({"part": "HDR4", "pad": "1", "shape": "rect"})).unwrap();
    s.run("part.graphic.add", json!({"part": "HDR4", "shape": "rect", "a": ["-1.27mm", "1.27mm"], "b": ["8.89mm", "-1.27mm"]})).unwrap();
    let c = s.run("part.courtyard.fit", json!({"part": "HDR4"})).unwrap();
    assert!(c["courtyard"][0][0].as_i64().unwrap() < -1_270_000);
    // Undo covers the editor: the courtyard goes, then comes back.
    s.undo().unwrap();
    assert!(!open_part(&mut s, "HDR4").unwrap().footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { layer, .. } if *layer == pcb::Layer::COURTYARD)));
    s.redo().unwrap();
    // Refusals say what to do.
    assert!(s.run("part.pin.add", json!({"part": "HDR4", "at": [0, 0], "number": "1"})).unwrap_err().to_string().contains("already has pin 1"));
    assert!(s.run("part.pad.add", json!({"part": "HDR4", "at": [0, 0], "size": ["1mm", "1mm"], "hole": "1.2mm"})).unwrap_err().to_string().contains("does not fit"));
    assert!(s.run("part.pin.set", json!({"part": "NOPE", "pin": "1"})).unwrap_err().to_string().contains("not open"));
    let saved = s.run("part.save", json!({"part": "HDR4"})).unwrap();
    assert!(coppercraft_parts::cclib::load(&dir.join("t.cclib")).unwrap().iter().any(|p| p.id == "HDR4"), "{saved}");
    assert_eq!(saved["verified"], "no");
    let placed = s.run("sch.place.part", json!({"sheet": 0, "part": "HDR4", "at": ["1000mil", "1000mil"]})).unwrap();
    assert!(placed["pins"].as_array().unwrap().len() == 4, "{placed}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn saved_project(name: &str) -> (Session, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("coppercraft-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = crate::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
    (s, dir)
}

fn two_pin_part(s: &mut Session, id: &str, mpn: &str) {
    s.run("part.new", json!({"id": id, "prefix": "U", "mpn": mpn})).unwrap();
    s.run("part.pin.add", json!({"part": id, "at": ["-300mil", "0mil"], "side": "left", "name": "A"})).unwrap();
    s.run("part.pin.add", json!({"part": id, "at": ["300mil", "0mil"], "side": "right", "name": "B"})).unwrap();
}

#[test]
fn parameters_are_set_removed_saved_and_reach_placed_parts() {
    let (mut s, dir) = saved_project("part-params");
    two_pin_part(&mut s, "FILT-1", "");
    let r = s.run("part.param.set", json!({"part": "FILT-1", "name": "Tolerance", "value": "1%"})).unwrap();
    assert_eq!(r["params"], json!([{"name": "Tolerance", "value": "1%"}]));
    // A second spelling changes the same parameter in place; several can be given at once.
    s.run("part.param.set", json!({"part": "FILT-1", "params": {"tolerance": "5%", "Voltage": "50V"}})).unwrap();
    let p = open_part(&mut s, "FILT-1").unwrap();
    assert_eq!(p.param("Tolerance"), Some("5%"));
    assert_eq!(p.params.len(), 2);
    // MPN is a field of the part, not a second copy in the list.
    s.run("part.param.set", json!({"part": "FILT-1", "name": "MPN", "value": "ABC-123"})).unwrap();
    let p = open_part(&mut s, "FILT-1").unwrap();
    assert_eq!(p.mpn, "ABC-123");
    assert!(p.param("MPN").is_none());
    s.run("part.param.remove", json!({"part": "FILT-1", "name": "VOLTAGE"})).unwrap();
    let e = s.run("part.param.remove", json!({"part": "FILT-1", "name": "Voltage"})).unwrap_err().to_string();
    assert!(e.contains("no parameter") && e.contains("Tolerance"), "{e}");
    assert!(s.run("part.param.set", json!({"part": "FILT-1", "name": "X"})).unwrap_err().to_string().contains("both `name` and `value`"));
    assert!(s.run("part.param.set", json!({"part": "FILT-1"})).unwrap_err().to_string().contains("nothing to set"));
    s.run("part.save", json!({"part": "FILT-1"})).unwrap();
    let saved = coppercraft_parts::cclib::load(&dir.join("t.cclib")).unwrap();
    assert_eq!(saved.iter().find(|p| p.id == "FILT-1").unwrap().param("Tolerance"), Some("5%"));
    s.run("sch.place.part", json!({"sheet": 0, "part": "FILT-1", "at": ["1000mil", "1000mil"]})).unwrap();
    let comp = s.project.sch_components().next().unwrap().1.clone();
    assert_eq!(coppercraft_model::param(&comp.params, "Tolerance"), Some("5%"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saving_a_second_part_with_the_same_mpn_is_refused_with_both_names() {
    let (mut s, dir) = saved_project("part-dup-mpn");
    two_pin_part(&mut s, "AMP-A", "OPA-1");
    s.run("part.save", json!({"part": "AMP-A"})).unwrap();
    two_pin_part(&mut s, "AMP-B", "opa-1");
    let e = s.run("part.save", json!({"part": "AMP-B"})).unwrap_err().to_string();
    assert!(e.contains("AMP-A") && e.contains("AMP-B") && e.contains("allow_duplicate_mpn"), "{e}");
    // Re-saving the part itself is not a duplicate.
    s.run("part.save", json!({"part": "AMP-A"})).unwrap();
    s.run("part.save", json!({"part": "AMP-B", "allow_duplicate_mpn": true})).unwrap();
    // Once both are in the file, editing one is not refused again, only warned about.
    let r = s.run("part.save", json!({"part": "AMP-B"})).unwrap();
    assert!(r["duplicate_mpn"].as_str().is_some_and(|w| w.contains("AMP-A")), "{r}");
    // A part with no MPN never counts.
    two_pin_part(&mut s, "BLANK-1", "");
    two_pin_part(&mut s, "BLANK-2", "");
    s.run("part.save", json!({"part": "BLANK-1"})).unwrap();
    s.run("part.save", json!({"part": "BLANK-2"})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shared_pin_numbers_can_be_edited_and_removed_by_unit_and_row() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "SHARED", "prefix": "U"})).unwrap();
    s.run("part.pin.add", json!({"part": "SHARED", "at": [0, 0], "number": "1", "name": "Common"})).unwrap();
    s.run("part.unit.add", json!({"part": "SHARED"})).unwrap();
    let part = open_part(&mut s, "SHARED").unwrap();
    part.units[1].pins = vec![part.units[0].pins[0].clone(), part.units[0].pins[0].clone()];
    s.run("part.pin.set", json!({"part": "SHARED", "pin": "1", "unit": 2, "index": 1, "name": "Second row"})).unwrap();
    let part = open_part(&mut s, "SHARED").unwrap();
    assert_eq!(part.units[0].pins[0].name, "Common");
    assert_eq!(part.units[1].pins[0].name, "Common");
    assert_eq!(part.units[1].pins[1].name, "Second row");

    assert!(s.run("part.pin.remove", json!({"part": "SHARED", "pin": "9", "unit": 2, "index": 1})).is_err());
    s.run("part.pin.remove", json!({"part": "SHARED", "pin": "1", "unit": 2, "index": 1})).unwrap();
    let part = open_part(&mut s, "SHARED").unwrap();
    assert_eq!(part.units.iter().map(|unit| unit.pins.len()).collect::<Vec<_>>(), [1, 1]);
    assert_eq!(part.symbol, part.units[0]);
}

#[test]
fn a_footprint_is_generated_from_datasheet_numbers_and_kept_for_review() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "OPA", "prefix": "U"})).unwrap();
    let r = s.run("part.footprint.generate", json!({"part": "OPA", "kind": "soic", "dims": {"pins": 8, "span": [5.8, 6.2]}})).unwrap();
    assert_eq!(r["pads"], 8);
    let p = open_part(&mut s, "OPA").unwrap();
    let src = p.footprint_source.clone().unwrap();
    assert_eq!(src["dims"]["span"], json!([5.8, 6.2]));
    assert!(src["standard"].as_str().unwrap().contains("IPC-7351B"));
    assert!(p.verified.is_none());
    let saved: coppercraft_parts::Part = serde_json::from_str(&serde_json::to_string(&*p).unwrap()).unwrap();
    assert_eq!(saved.footprint_source, Some(src));
    let e = s.run("part.footprint.generate", json!({"part": "OPA", "kind": "qfp", "dims": {"pins": 32}})).unwrap_err().to_string();
    assert!(e.contains("pitch"), "{e}");
    assert_eq!(open_part(&mut s, "OPA").unwrap().footprint.name, "SOIC-8_3.9x4.9mm_P1.27mm", "a refused generate changes nothing");
}

#[test]
fn a_misspelled_option_in_a_footprint_generator_is_refused() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "OPA", "prefix": "U"})).unwrap();
    let before = open_part(&mut s, "OPA").unwrap().footprint.clone();
    let e = s.run("part.footprint.generate", json!({"part": "OPA", "kind": "soic", "dims": {"pins": 8, "pich": 1.27}})).unwrap_err().to_string();
    assert!(e.contains(r#"no option "dims.pich" for part.footprint.generate: did you mean "dims.pitch"?"#), "{e}");
    assert_eq!(open_part(&mut s, "OPA").unwrap().footprint, before, "a refused generate changes nothing");
    let valid = json!({"part": "OPA", "kind": "soic", "density": "B", "dims": {"pins": 8, "pitch": 1.27, "span": [5.8, 6.2], "lead_len": [0.4, 1.27], "lead_w": [0.31, 0.51]}});
    assert_eq!(s.run("part.footprint.generate", valid).unwrap()["pads"], 8);

    let (mut s, dir) = saved_project("part-generator-typo");
    let pins = "1, A\n2, B\n3, C\n4, D\n5, E\n6, F\n7, G\n8, H";
    let typo = json!({"mpn": "SOIC8", "pins_csv": pins, "footprint": {"generator": "soic", "pins": 8, "pich": 1.27}});
    let e = s.run("library.create_part", typo).unwrap_err().to_string();
    assert!(e.contains(r#"no option "footprint.pich" for library.create_part: did you mean "footprint.pitch"?"#), "{e}");
    assert!(s.project_parts.is_empty(), "a refused create_part adds nothing");
    let bad_dims = json!({"mpn": "SOIC8", "pins_csv": pins, "footprint": {"ipc": "soic", "dims": {"pins": 8, "pich": 1.27}}});
    let e = s.run("library.create_part", bad_dims).unwrap_err().to_string();
    assert!(e.contains(r#"no option "footprint.dims.pich" for library.create_part: did you mean "footprint.dims.pitch"?"#), "{e}");
    let good = json!({"mpn": "SOIC8", "pins_csv": pins, "footprint": {"generator": "soic", "pins": 8}});
    assert_eq!(s.run("library.create_part", good).unwrap()["pins"], 8);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_footprint_wizard_takes_a_density_level() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "OPA", "prefix": "U"})).unwrap();
    let dims = json!({"pins": 8, "span": [5.8, 6.2], "lead_len": [0.4, 1.27], "lead_w": [0.31, 0.51]});
    let pad1 = |s: &mut Session| open_part(s, "OPA").unwrap().footprint.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(p) if p.name == "1" => Some(p.size.x), _ => None }).unwrap();
    let r = s.run("part.footprint.generate", json!({"part": "OPA", "kind": "soic", "density": "A", "dims": dims})).unwrap();
    assert_eq!(r["source"]["density"], "A");
    assert!(r["source"]["standard"].as_str().unwrap().contains("density A (most)"));
    let most = pad1(&mut s);
    s.run("part.footprint.generate", json!({"part": "OPA", "kind": "soic", "density": "least", "dims": dims})).unwrap();
    assert!(pad1(&mut s) < most, "density C lands are shorter than A");
    let e = s.run("part.footprint.generate", json!({"part": "OPA", "kind": "soic", "density": "X", "dims": dims})).unwrap_err().to_string();
    assert!(e.contains("A (most)"), "{e}");
    assert!(open_part(&mut s, "OPA").unwrap().verified.is_none(), "a wizard part is unverified");
}

#[test]
fn a_symbol_is_laid_out_from_a_pasted_pin_table() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "AMP", "prefix": "U"})).unwrap();
    let r = s.run("part.symbol.from_pins", json!({"part": "AMP", "table": "1\tOUT\tout\n2\tV-\tpower\n3\tIN+\tin\n4\tIN-\tin\n5\tV+\tpower"})).unwrap();
    assert_eq!((r["left"].as_u64(), r["right"].as_u64(), r["top"].as_u64(), r["bottom"].as_u64()), (Some(2), Some(1), Some(1), Some(1)));
    let r = s.run("part.symbol.from_pins", json!({"part": "AMP", "pins": [{"number": 1, "name": "A", "type": "in", "side": "right"}]})).unwrap();
    assert_eq!(r["right"], 1);
    assert_eq!(open_part(&mut s, "AMP").unwrap().symbol.pins[0].number, "1");
    let e = s.run("part.symbol.from_pins", json!({"part": "AMP", "table": "1,A\n1,B"})).unwrap_err().to_string();
    assert!(e.contains("twice"), "{e}");
    assert_eq!(open_part(&mut s, "AMP").unwrap().symbol.pins.len(), 1, "a refused table changes nothing");
}

/// A QFN's exposed pad is numbered after the last lead; a pin table that calls it EP is
/// caught by both from_pins and the generator, naming the pin and the pad.
#[test]
fn a_pin_with_no_pad_and_a_pad_with_no_pin_are_named() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "HUB", "prefix": "U"})).unwrap();
    let dims = json!({"pins": 16, "pitch": 0.5, "body": [2.9, 3.1], "lead_len": [0.3, 0.5], "lead_w": [0.18, 0.3], "ep": [1.68, 1.68]});
    // No pins yet: nothing to compare against.
    let r = s.run("part.footprint.generate", json!({"part": "HUB", "kind": "qfn", "dims": dims})).unwrap();
    assert_eq!(r["pads"], 17);
    assert!(r.get("warning").is_none(), "{r}");
    let table = |ep: &str| (1..=16).map(|n| format!("{n},P{n},passive\n")).collect::<String>() + &format!("{ep},GND,power");
    let r = s.run("part.symbol.from_pins", json!({"part": "HUB", "table": table("EP")})).unwrap();
    let w = r["warning"].as_str().unwrap_or_default();
    assert!(w.contains("pins with no pad: EP") && w.contains("pads with no pin: 17"), "{r}");
    assert_eq!((r["pins_without_pads"].clone(), r["pads_without_pins"].clone()), (json!(["EP"]), json!(["17"])));
    // Keeping the name EP in the generator matches that table.
    let r = s.run("part.footprint.generate", json!({"part": "HUB", "kind": "qfn", "dims": {"pins": 16, "pitch": 0.5, "body": [2.9, 3.1], "lead_len": [0.3, 0.5], "lead_w": [0.18, 0.3], "ep": [1.68, 1.68], "ep_name": "EP"}})).unwrap();
    assert!(r.get("warning").is_none(), "{r}");
    // The datasheet's number matches the default.
    s.run("part.footprint.generate", json!({"part": "HUB", "kind": "qfn", "dims": dims})).unwrap();
    let r = s.run("part.symbol.from_pins", json!({"part": "HUB", "table": table("17")})).unwrap();
    assert!(r.get("warning").is_none(), "{r}");
    s.run("part.pin.remove", json!({"part": "HUB", "pin": "3"})).unwrap();
    let r = s.run("part.footprint.generate", json!({"part": "HUB", "kind": "qfn", "dims": dims})).unwrap();
    assert_eq!(r["pads_without_pins"], json!(["3"]), "{r}");
    assert!(r["warning"].as_str().unwrap_or_default().contains("pads with no pin: 3"), "{r}");
}

#[test]
fn editing_a_builtin_makes_an_unverified_copy_that_placing_uses() {
    let dir = std::env::temp_dir().join(format!("coppercraft-part-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = crate::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
    let o = s.run("part.open", json!({"part": "RES-0603"})).unwrap();
    assert_eq!((o["part"].as_str(), o["copy"].as_bool()), (Some("RES-0603-EDIT"), Some(true)));
    assert_eq!(s.library.get("RES-0603").unwrap().trust().label(), "reference-checked");
    s.run("part.pad.set", json!({"part": "RES-0603-EDIT", "pad": "1", "size": ["1.2mm", "1mm"]})).unwrap();
    assert!(open_part(&mut s, "RES-0603-EDIT").unwrap().verified.is_none());
    s.run("part.save", json!({"part": "RES-0603-EDIT"})).unwrap();
    let wide = s.library.get("RES-0603-EDIT").unwrap();
    assert_eq!(pads(&wide.footprint).find(|p| p.name == "1").unwrap().size.x, 1_200_000);
    // Saving again after another edit replaces the library copy.
    s.run("part.pad.set", json!({"part": "RES-0603-EDIT", "pad": "2", "size": ["1.2mm", "1mm"]})).unwrap();
    s.run("part.save", json!({"part": "RES-0603-EDIT"})).unwrap();
    assert_eq!(s.library.parts.iter().filter(|p| p.id == "RES-0603-EDIT").count(), 1);
    assert_eq!(pads(&s.library.get("RES-0603-EDIT").unwrap().footprint).find(|p| p.name == "2").unwrap().size.x, 1_200_000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pad_array_with_a_huge_count_is_refused_instead_of_overflowing() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "BIG"})).unwrap();
    let huge = usize::MAX / 2 + 1;
    let e = s.run("part.pad.array", json!({"part": "BIG", "at": [0, 0], "count": huge, "rows": 2, "row_pitch": ["1mm", 0], "pitch": ["1mm", 0], "size": ["1mm", "1mm"]})).unwrap_err().to_string();
    assert!(e.contains("up to 1000 pads"), "{e}");
    assert_eq!(pads(&s.editing[0].footprint).count(), 0);
}

#[test]
fn a_pin_and_pad_differing_only_in_case_match() {
    let (mut s, dir) = saved_project("part-case-pin-pad");
    s.run("part.new", json!({"id": "CASE"})).unwrap();
    s.run("part.pin.add", json!({"part": "CASE", "at": [0, 0], "number": "a5"})).unwrap();
    s.run("part.pad.add", json!({"part": "CASE", "at": [0, 0], "name": "A5", "size": ["1mm", "1mm"]})).unwrap();
    let saved = s.run("part.save", json!({"part": "CASE"})).unwrap();
    assert!(saved.get("warning").is_none(), "{saved}");
    s.run("part.pad.add", json!({"part": "CASE", "at": ["2mm", 0], "name": "B6", "size": ["1mm", "1mm"]})).unwrap();
    let saved = s.run("part.save", json!({"part": "CASE"})).unwrap();
    assert!(saved["warning"].as_str().is_some_and(|w| w.contains("pads with no pin: B6") && !w.contains("a5")), "{saved}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn removing_a_part_parameter_needs_a_name_and_trims_it() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "PT"})).unwrap();
    s.run("part.param.set", json!({"part": "PT", "name": "Tolerance", "value": "1%"})).unwrap();
    let e = s.run("part.param.remove", json!({"part": "PT", "name": "  "})).unwrap_err().to_string();
    assert!(e.contains("name"), "{e}");
    s.run("part.param.remove", json!({"part": "PT", "name": " Tolerance "})).unwrap();
    let p = open_part(&mut s, "PT").unwrap();
    assert!(coppercraft_model::param(&p.params, "Tolerance").is_none());
}

/// Fit Courtyard changes only the courtyard, leaves silkscreen byte for byte, and undo puts the old
/// courtyard back.
#[test]
fn fit_courtyard_leaves_silkscreen_alone_and_undo_restores_everything() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "SILK"})).unwrap();
    s.run("part.pad.add", json!({"part": "SILK", "at": [0, 0], "size": ["1mm", "1mm"], "name": "1"})).unwrap();
    s.run("part.courtyard.fit", json!({"part": "SILK"})).unwrap();
    s.run("part.graphic.add", json!({"part": "SILK", "shape": "line", "a": ["-2mm", 0], "b": ["2mm", 0], "layer": "silk"})).unwrap();
    let before = s.editing[0].footprint.clone();
    let off_courtyard = |fp: &pcb::Footprint| fp.items.iter().filter(|i| !matches!(&i.kind, pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } if *layer == pcb::Layer::COURTYARD)).cloned().collect::<Vec<_>>();
    let r = s.run("part.courtyard.fit", json!({"part": "SILK"})).unwrap();
    assert_eq!(r["courtyard"], json!([[-2_250_000, -750_000], [2_250_000, 750_000]]));
    assert_eq!(off_courtyard(&s.editing[0].footprint), off_courtyard(&before), "silkscreen changed");
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.editing[0].footprint, before, "undo did not put everything back");
}

#[test]
fn a_dot_outside_the_body_does_not_grow_the_courtyard() {
    let mut s = crate::session();
    for (id, body) in [
        ("DOT-A", json!({"part": "DOT-A", "shape": "rect", "a": ["-1mm", "-0.5mm"], "b": ["1mm", "0.5mm"], "layer": "assembly"})),
        ("DOT-F", json!({"part": "DOT-F", "shape": "rect", "a": ["-1mm", "-0.5mm"], "b": ["1mm", "0.5mm"], "layer": "mechanical1"})),
        ("DOT-3", json!({"part": "DOT-3", "height": "1mm", "rect": [["-1mm", "-0.5mm"], ["1mm", "0.5mm"]]})),
    ] {
        s.run("part.new", json!({"id": id})).unwrap();
        s.run("part.pad.add", json!({"part": id, "at": [0, 0], "size": ["1mm", "1mm"], "name": "1"})).unwrap();
        if id == "DOT-3" {
            s.run("part.body.add", body).unwrap();
        } else {
            s.run("part.graphic.add", body).unwrap();
        }
        s.run("part.graphic.add", json!({"part": id, "shape": "region", "layer": "silk", "points": [["4mm", "-0.2mm"], ["5mm", "-0.2mm"], ["5mm", "0.2mm"], ["4mm", "0.2mm"]]})).unwrap();
        let r = s.run("part.courtyard.fit", json!({"part": id})).unwrap();
        assert_eq!(r["courtyard"], json!([[-1_250_000, -750_000], [1_250_000, 750_000]]), "{id}: {r}");
    }
    // With no other body drawing, the silk outline counts but its pin 1 dot still does not.
    s.run("part.new", json!({"id": "DOT-S"})).unwrap();
    s.run("part.pad.add", json!({"part": "DOT-S", "at": [0, 0], "size": ["1mm", "1mm"], "name": "1"})).unwrap();
    s.run("part.graphic.add", json!({"part": "DOT-S", "shape": "rect", "a": ["-2mm", "-1mm"], "b": ["2mm", "1mm"], "layer": "silk"})).unwrap();
    s.run("part.graphic.add", json!({"part": "DOT-S", "shape": "region", "layer": "silk", "points": [["4mm", "-0.2mm"], ["5mm", "-0.2mm"], ["5mm", "0.2mm"], ["4mm", "0.2mm"]]})).unwrap();
    let r = s.run("part.courtyard.fit", json!({"part": "DOT-S"})).unwrap();
    assert_eq!(r["courtyard"], json!([[-2_250_000, -1_250_000], [2_250_000, 1_250_000]]));
}

#[test]
fn a_footprint_with_pads_only_gets_a_courtyard_around_its_pads() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "PADS-ONLY"})).unwrap();
    s.run("part.pad.add", json!({"part": "PADS-ONLY", "at": ["-1mm", 0], "size": ["1mm", "1mm"], "name": "1"})).unwrap();
    s.run("part.pad.add", json!({"part": "PADS-ONLY", "at": ["1mm", 0], "size": ["1mm", "1mm"], "name": "2"})).unwrap();
    let r = s.run("part.courtyard.fit", json!({"part": "PADS-ONLY"})).unwrap();
    assert_eq!(r["courtyard"], json!([[-1_750_000, -750_000], [1_750_000, 750_000]]));
}

#[test]
fn trimming_silk_says_how_much_it_removed() {
    let mut s = crate::session();
    s.run("part.new", json!({"id": "TRIM"})).unwrap();
    s.run("part.pad.add", json!({"part": "TRIM", "at": [0, 0], "size": ["1mm", "1mm"], "name": "1"})).unwrap();
    s.run("part.graphic.add", json!({"part": "TRIM", "shape": "line", "a": ["-2mm", 0], "b": ["2mm", 0], "layer": "silk"})).unwrap();
    let r = s.run("part.silk.trim", json!({"part": "TRIM"})).unwrap();
    assert!(r["removed"].as_i64().unwrap() > 0, "{r}");
    let items = &s.editing[0].footprint.items;
    assert_eq!(items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Track { layer: pcb::Layer::TopOverlay, .. })).count(), 2, "the line is cut at the pad");
}
