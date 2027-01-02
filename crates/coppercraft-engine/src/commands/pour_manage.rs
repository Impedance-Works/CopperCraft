//! The Polygon Pour Manager's commands: list the pours with their state, and change the pour
//! order (the first pour takes the copper; later ones keep clear of it). An order change never
//! repours: the pours it reaches go out of date.

use super::board_mut;
use crate::{Command, Error, params};
use coppercraft_model::{Id, pcb};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_POUR_LIST, &PCB_POUR_REORDER, &PCB_POUR_SMALLEST_FIRST, &PCB_POUR_UNBLOCK]
}

/// A layer as the commands take it: "top", "bottom", the copper number or the layer's name.
pub(super) fn layer_arg(b: &pcb::Board, l: pcb::Layer) -> Value {
    let last = b.stack.copper_count().max(2) as u8 - 1;
    match l {
        pcb::Layer::Copper(0) => json!("top"),
        pcb::Layer::Copper(n) if n == last => json!("bottom"),
        pcb::Layer::Copper(n) => json!(n),
        pcb::Layer::Mechanical(n) => json!(format!("mechanical{n}")),
        pcb::Layer::Plane(n) => b.stack.layers.iter().find(|x| x.layer == Some(pcb::Layer::Plane(n))).map_or_else(|| json!(format!("Plane({n})")), |x| json!(x.name)),
        l => json!(format!("{l:?}")),
    }
}

/// Every pour of board `b` in pour order, then the shelved ones.
pub fn listing(b: &pcb::Board) -> Vec<Value> {
    let stale = coppercraft_pour::stale(b);
    let blocked = coppercraft_pour::blocked(b);
    let enclosed = coppercraft_pour::enclosed(b);
    let ids = |v: &[Id]| json!(v.iter().map(|i| i.0).collect::<Vec<_>>());
    let row = |it: &pcb::Item, state: &str| {
        let pcb::Kind::Pour(p) = &it.kind else { return None };
        let net = p.net.and_then(|n| b.net_name(n));
        let mut row = json!({"id": it.id.0, "name": p.name, "net": net, "layer": layer_arg(b, p.layer), "order": p.order, "state": state, "islands": p.fill.len(), "area_mm2": super::pour::area_mm2(p)});
        if let Some(x) = blocked.iter().find(|x| x.id == it.id) {
            row["blocked_by"] = ids(&x.by);
        }
        if let Some(by) = enclosed.get(&it.id) {
            row["inside"] = ids(by);
        }
        Some(row)
    };
    let on = coppercraft_pour::pour_ids(b).into_iter().filter_map(|id| {
        let it = b.items.iter().find(|i| i.id == id)?;
        let empty = matches!(&it.kind, pcb::Kind::Pour(p) if p.fill.is_empty());
        row(it, if stale.contains(&id) { "out of date" } else if empty { "empty" } else { "poured" })
    });
    on.chain(b.shelved.iter().filter_map(|it| row(it, "shelved"))).collect()
}

cmd!(PCB_POUR_LIST, "pcb.pour.list", "Polygon Pours", "List the board's polygon pours in pour order (lower pours are poured first, and later ones keep clear of their copper), each with `id`, `name`, `net`, `layer`, `order`, `state` (\"poured\", \"out of date\", \"empty\" or \"shelved\"), `islands` and `area_mm2`, and `blocked_by` (the ids of the pours above it that cover all of it) on one that can never fill: pcb.pour.unblock fixes that. A pour drawn wholly inside others of other nets on its layer is poured before them whatever its `order`, and lists them in `inside`. Shelved pours come last.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.pour.list", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        Ok(json!({"pours": listing(b)}))
    });

cmd!(PCB_POUR_REORDER, "pcb.pour.reorder", "Set Pour Order", "Set the pour order: `ids` lists every pour on the board (not the shelved ones) once, first poured first. Where pours overlap, the earlier one takes the copper and later ones keep clear of it. A pour drawn wholly inside one of another net on its layer is always poured before it: `notes` says so where `ids` asks for the other way round. Nothing is repoured: `stale_pours` lists the pours the new order put out of date, for pcb.pour.repour. pcb.pour.smallest_first works out an order.", edits: true,
    example: json!({"board": 0, "ids": [51, 50]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, ids: Vec<u64> }
        let a: A = params("pcb.pour.reorder", v)?;
        let b = board_mut(s, a.board)?;
        let have = coppercraft_pour::pour_ids(b);
        let name = |id: Id| match b.items.iter().find(|i| i.id == id).map(|i| &i.kind) {
            Some(pcb::Kind::Pour(p)) => format!("{} (id {})", p.name, id.0),
            _ => format!("id {}", id.0),
        };
        let list = || have.iter().map(|i| name(*i)).collect::<Vec<_>>().join(", ");
        if let Some(bad) = a.ids.iter().find(|i| !have.contains(&Id(**i))) {
            return Err(Error::Refused(format!("id {bad} is not a pour on the board; its pours in order are {}", list())));
        }
        if let Some((i, dup)) = a.ids.iter().enumerate().find(|(i, x)| a.ids[..*i].contains(x)) {
            return Err(Error::Refused(format!("{} is listed twice (positions {} and {}); list each pour once", name(Id(*dup)), a.ids.iter().position(|x| x == dup).unwrap_or(0) + 1, i + 1)));
        }
        let missing: Vec<String> = have.iter().filter(|i| !a.ids.contains(&i.0)).map(|i| name(*i)).collect();
        if !missing.is_empty() {
            return Err(Error::Refused(format!("the new order leaves out {}; list every pour once (pcb.pour.list gives them in their current order)", missing.join(", "))));
        }
        let new: Vec<(Id, u32)> = a.ids.iter().zip(0..).map(|(id, n)| (Id(*id), n)).collect();
        coppercraft_pour::set_orders(b, &new);
        let mut out = ordered(b);
        let notes = inside_notes(b, &a.ids);
        if !notes.is_empty() {
            out["notes"] = json!(notes);
        }
        Ok(out)
    });

/// Why the order `asked` for does nothing between a pour and the ones it lies inside.
fn inside_notes(b: &pcb::Board, asked: &[u64]) -> Vec<String> {
    let at = |id: &Id| asked.iter().position(|i| *i == id.0);
    coppercraft_pour::enclosed(b).into_iter().filter_map(|(id, by)| {
        let after: Vec<Id> = by.into_iter().filter(|o| at(o) < at(&id)).collect();
        (!after.is_empty()).then(|| format!("{} (id {}) lies wholly inside {}, so it is still poured first: the order between them does nothing", pour_label(b, id), id.0, labels(b, &after)))
    }).collect()
}

/// The pours in their new order, with those now out of date.
fn ordered(b: &pcb::Board) -> Value {
    let pours = listing(b);
    let on = || pours.iter().filter(|p| p["state"] != "shelved");
    let stale: Vec<Value> = on().filter(|p| p["state"] == "out of date").map(|p| p["id"].clone()).collect();
    json!({"order": on().map(|p| p["id"].clone()).collect::<Vec<_>>(), "stale_pours": stale, "pours": pours})
}

cmd!(PCB_POUR_SMALLEST_FIRST, "pcb.pour.smallest_first", "Smallest First", "Set the pour order so that on each layer the pour with the smallest outline is poured first: a small pour inside a big one gets its copper and the big one flows round it. Nothing is repoured: `stale_pours` lists the pours the new order put out of date, for pcb.pour.repour.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.pour.smallest_first", v)?;
        let b = board_mut(s, a.board)?;
        if coppercraft_pour::pour_ids(b).is_empty() {
            return Err(Error::Refused("the board has no pours to put in order (pcb.pour.add places one)".into()));
        }
        coppercraft_pour::smallest_first(b);
        Ok(ordered(b))
    });

cmd!(PCB_POUR_UNBLOCK, "pcb.pour.unblock", "Fix Pour Order", "Make pour `id`, which can never fill because pours of other nets above it cover all of it (`blocked_by` in pcb.pour.list, `pour_blocked` in pcb.drc), pour before them: it moves just above them in the pour order. Nothing is repoured: `stale_pours` lists the pours to repour with pcb.pour.repour.", edits: true,
    example: json!({"board": 0, "id": 50}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, id: u64 }
        let a: A = params("pcb.pour.unblock", v)?;
        let b = board_mut(s, a.board)?;
        let name = super::pour::pour_mut(b, a.id)?.name.clone();
        let by = coppercraft_pour::unblock(b, Id(a.id)).ok_or_else(|| Error::Refused(format!("no pour above {name} covers all of it, so its place in the pour order does not keep it from filling. Repour it (pcb.pour.repour), and if it is still empty the answer says why")))?;
        let mut out = ordered(b);
        out["moved_above"] = json!(by.iter().map(|i| i.0).collect::<Vec<_>>());
        Ok(out)
    });

/// Pour `id` as people know it: its net, or its name when it has none.
pub fn pour_label(b: &pcb::Board, id: Id) -> String {
    match b.items.iter().find(|i| i.id == id).map(|i| (&i.kind, i.net)) {
        Some((pcb::Kind::Pour(p), net)) => p.net.or(net).and_then(|n| b.net_name(n)).unwrap_or(&p.name).to_string(),
        _ => format!("pour {}", id.0),
    }
}

/// The pours that keep one from filling, in words: "GND", "GND and VIN".
pub fn labels(b: &pcb::Board, by: &[Id]) -> String {
    let mut names: Vec<String> = vec![];
    for n in by.iter().map(|i| pour_label(b, *i)) {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    let last = names.pop().unwrap_or_default();
    if names.is_empty() { last } else { format!("{} and {last}", names.join(", ")) }
}

/// pcb.drc's warning for each pour that can never fill, shaped like a coppercraft-drc violation, at the
/// pour's first corner.
pub(super) fn blocked_violations(b: &pcb::Board) -> Vec<Value> {
    coppercraft_pour::blocked(b).into_iter().filter_map(|x| {
        let it = b.items.iter().find(|i| i.id == x.id)?;
        let pcb::Kind::Pour(p) = &it.kind else { return None };
        let items: Vec<Id> = std::iter::once(x.id).chain(x.by.iter().copied()).collect();
        let extra = coppercraft_pour::same_name_extra(b, it, p);
        Some(json!({
            "kind": "pour_blocked",
            "severity": "warning",
            "message": format!("pour {}{extra} will never pour: {} above it in the pour order covers all of it (pcb.pour.unblock moves it up)", p.name, labels(b, &x.by)),
            "at": p.outline.first().copied().unwrap_or_default(),
            "items": items.iter().map(|i| json!({"item": i.0})).collect::<Vec<_>>(),
            "objects": items.iter().map(|i| coppercraft_drc::names::describe(b, &coppercraft_drc::ItemRef::Item(*i))).collect::<Vec<_>>(),
        }))
    }).collect()
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::{Value, json};

    /// Nothing summed is -0.0, which the manager would show as `-0.0 mm²`.
    #[test]
    fn an_empty_pour_has_an_area_of_plain_zero() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.pour.add", json!({"board": 0, "layer": "top", "points": [["40mm", "2mm"], ["50mm", "2mm"], ["50mm", "9mm"]]})).unwrap();
        let list = s.run("pcb.pour.list", json!({"board": 0})).unwrap();
        assert_eq!((&list["pours"][0]["state"], list["pours"][0]["area_mm2"].to_string().as_str()), (&json!("empty"), "0.0"));
    }

    /// Two pours on the top layer that overlap in the middle: GND drawn first, then VIN, which so is on top.
    fn overlapping() -> (Session, u64, u64) {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        let mut pour = |net: &str, x0: &str, x1: &str| s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": "top", "points": [[x0, "2mm"], [x1, "2mm"], [x1, "18mm"], [x0, "18mm"]], "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap();
        let g = pour("GND", "2mm", "20mm");
        let v = pour("VIN", "10mm", "28mm");
        (s, g, v)
    }

    fn list(s: &mut Session) -> Vec<Value> {
        s.run("pcb.pour.list", json!({"board": 0})).unwrap()["pours"].as_array().unwrap().clone()
    }

    fn area(l: &[Value], net: &str) -> f64 {
        l.iter().find(|p| p["net"] == net).unwrap()["area_mm2"].as_f64().unwrap()
    }

    fn repour(s: &mut Session) {
        s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    }

    #[test]
    fn a_new_pour_goes_on_top_and_an_order_change_waits_for_a_repour() {
        let (mut s, g, v) = overlapping();
        let l = list(&mut s);
        assert_eq!(l.iter().map(|p| (p["net"].as_str().unwrap(), p["state"].as_str().unwrap())).collect::<Vec<_>>(), [("VIN", "poured"), ("GND", "out of date")]);
        repour(&mut s);
        let l = list(&mut s);
        assert!(l.iter().all(|p| p["state"] == "poured" && p["layer"] == "top"), "{l:?}");
        assert!(area(&l, "VIN") > area(&l, "GND"), "VIN takes the overlap");

        let fills = coppercraft_pour::fills_poured();
        let r = s.run("pcb.pour.reorder", json!({"board": 0, "ids": [g, v]})).unwrap();
        assert_eq!((&r["order"], &r["stale_pours"]), (&json!([g, v]), &json!([g, v])));
        assert_eq!(coppercraft_pour::fills_poured(), fills, "an order change poured");
        repour(&mut s);
        let l = list(&mut s);
        assert!(area(&l, "GND") > area(&l, "VIN"), "GND now takes the overlap");
        s.undo().unwrap();
        s.undo().unwrap();
        // Back in the old order, with the old fills.
        let l = list(&mut s);
        assert_eq!((l[0]["net"].as_str(), l[0]["state"].as_str(), l[1]["state"].as_str()), (Some("VIN"), Some("poured"), Some("poured")));

        // Shelved pours come last, and moving copper makes a pour out of date.
        s.run("pcb.tools.polygon_pours.shelve_selected", json!({"board": 0, "ids": [g]})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["15mm", "5mm"], ["25mm", "5mm"]], "width": "0.25mm", "net": "SIG"})).unwrap();
        let l = list(&mut s);
        assert_eq!(l.iter().map(|p| (p["net"].as_str().unwrap(), p["state"].as_str().unwrap())).collect::<Vec<_>>(), [("VIN", "out of date"), ("GND", "shelved")]);
    }

    /// A 50 x 30 mm board.
    fn bare() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "30mm"]})).unwrap();
        s
    }

    /// A pour `w` x `h` mm with its corner at `at`, keeping its islands.
    fn pour(s: &mut Session, net: &str, layer: &str, at: [u32; 2], w: u32, h: u32) -> u64 {
        let q = |x: u32, y: u32| [format!("{x}mm"), format!("{y}mm")];
        let points = [q(at[0], at[1]), q(at[0] + w, at[1]), q(at[0] + w, at[1] + h), q(at[0], at[1] + h)];
        s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": layer, "points": points, "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap()
    }

    fn order(s: &mut Session) -> Vec<u64> {
        list(s).iter().map(|p| p["id"].as_u64().unwrap()).collect()
    }

    /// Two GND pours side by side that together cover a pour at [20, 10], which lies inside neither.
    fn halves(s: &mut Session) -> [u64; 2] {
        [pour(s, "GND", "top", [2, 1], 23, 28), pour(s, "GND", "top", [25, 1], 15, 28)]
    }

    /// Repour All fills every pour, with no clearance error between them.
    fn all_fill(s: &mut Session) {
        repour(s);
        let l = list(s);
        assert!(l.iter().all(|p| p["state"] == "poured" && p.get("blocked_by").is_none()), "{l:?}");
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert!(drc["violations"].as_array().unwrap().iter().all(|v| v["kind"] != "clearance" && v["kind"] != "short" && v["kind"] != "pour_blocked"), "{drc}");
    }

    #[test]
    fn a_small_pour_inside_a_big_one_fills_whichever_is_drawn_first() {
        for small_first in [false, true] {
            let mut s = bare();
            let (mut g, mut v) = (0, 0);
            for small in [small_first, !small_first] {
                if small { v = pour(&mut s, "VCC", "top", [20, 10], 10, 10) } else { g = pour(&mut s, "GND", "top", [2, 1], 38, 28) }
            }
            assert_eq!(order(&mut s), [v, g], "small first: {small_first}");
            all_fill(&mut s);
            let l = list(&mut s);
            assert!((area(&l, "VCC") - 100.0).abs() < 1.0 && area(&l, "GND") < 38.0 * 28.0 - 100.0, "{l:?}");
        }
    }

    #[test]
    fn a_half_overlapped_pour_wins_when_new_and_same_net_pours_are_left_alone() {
        let mut s = bare();
        let g = pour(&mut s, "GND", "top", [2, 1], 38, 28);
        let v = pour(&mut s, "VCC", "top", [32, 10], 15, 10);
        assert_eq!(order(&mut s), [v, g]);
        all_fill(&mut s);
        let mut s = bare();
        pour(&mut s, "GND", "top", [2, 1], 38, 28);
        pour(&mut s, "GND", "top", [10, 5], 10, 10);
        repour(&mut s);
        let ids = order(&mut s);
        s.run("pcb.pour.reorder", json!({"board": 0, "ids": [ids[1], ids[0]]})).unwrap();
        assert!(list(&mut s).iter().all(|p| p.get("blocked_by").is_none()), "a pour inside one of its own net joins it");
    }

    #[test]
    fn nested_and_equal_pours() {
        // Drawn middle, inside, outside: each goes below what it encloses.
        let mut s = bare();
        let b = pour(&mut s, "VCC", "top", [10, 5], 20, 20);
        let a = pour(&mut s, "VIN", "top", [15, 10], 5, 5);
        let c = pour(&mut s, "GND", "top", [2, 1], 38, 28);
        assert_eq!(order(&mut s), [a, b, c]);
        all_fill(&mut s);
        // Two of one size: the new one wins, and the other can never fill.
        let mut s = bare();
        let old = pour(&mut s, "GND", "top", [5, 5], 10, 10);
        let new = pour(&mut s, "VCC", "top", [5, 5], 10, 10);
        let l = list(&mut s);
        assert_eq!((&l[0]["id"], &l[1]["id"], &l[1]["blocked_by"]), (&json!(new), &json!(old), &json!([new])));
    }

    #[test]
    fn a_new_pour_leaves_the_pours_it_does_not_reach_current() {
        let mut s = bare();
        let far = pour(&mut s, "GND", "bottom", [2, 1], 38, 28);
        let near = pour(&mut s, "GND", "top", [2, 1], 38, 28);
        let r = s.run("pcb.pour.add", json!({"board": 0, "net": "VCC", "layer": "top", "points": [["20mm", "10mm"], ["30mm", "10mm"], ["30mm", "20mm"]], "settings": {"remove_islands": false}})).unwrap();
        assert_eq!(r["stale_pours"], json!([near]), "{r}");
        assert!(list(&mut s).iter().any(|p| p["id"] == far && p["state"] == "poured"));
    }

    #[test]
    fn a_blocked_pour_is_in_the_checks_and_one_step_fixes_it() {
        let mut s = bare();
        let [l, r] = halves(&mut s);
        let v = pour(&mut s, "VCC", "top", [20, 10], 10, 10);
        s.run("pcb.pour.reorder", json!({"board": 0, "ids": [l, r, v]})).unwrap();
        let blocked = |s: &mut Session| {
            let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
            drc["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "pour_blocked").cloned().collect::<Vec<_>>()
        };
        // Known before and after the repour that empties it.
        assert_eq!(blocked(&mut s).len(), 1);
        let done = s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        assert!(done["pours"][2]["warning"].as_str().unwrap().contains("will never pour: GND above it"), "{done}");
        let found = blocked(&mut s);
        assert_eq!((found.len(), &found[0]["items"], &found[0]["severity"]), (1, &json!([{"item": v}, {"item": l}, {"item": r}]), &json!("warning")));
        assert!(found[0]["message"].as_str().unwrap().contains("GND above it in the pour order covers all of it"), "{found:?}");

        let fills = coppercraft_pour::fills_poured();
        let done = s.run("pcb.pour.unblock", json!({"board": 0, "id": v})).unwrap();
        assert_eq!((&done["order"], &done["moved_above"]), (&json!([l, v, r]), &json!([l, r])));
        assert_eq!(coppercraft_pour::fills_poured(), fills, "the fix poured");
        assert!(blocked(&mut s).is_empty());
        s.undo().unwrap();
        assert_eq!((order(&mut s), blocked(&mut s).len()), (vec![l, r, v], 1));
        s.redo().unwrap();
        all_fill(&mut s);
        let e = s.run("pcb.pour.unblock", json!({"board": 0, "id": v})).unwrap_err().to_string();
        assert!(e.contains("no pour above Polygon 3 covers all of it"), "{e}");
    }

    /// The fills are from the old order, where each had its own copper.
    #[test]
    fn a_pour_an_order_change_covers_is_blocked_before_any_repour() {
        let mut s = bare();
        let [l, r] = halves(&mut s);
        let v = pour(&mut s, "VCC", "top", [20, 10], 10, 10);
        all_fill(&mut s);
        s.run("pcb.pour.reorder", json!({"board": 0, "ids": [l, r, v]})).unwrap();
        assert_eq!(list(&mut s)[2]["blocked_by"], json!([l, r]));
        let done = s.run("pcb.pour.unblock", json!({"board": 0, "id": v})).unwrap();
        assert_eq!((&done["order"], &done["moved_above"]), (&json!([l, v, r]), &json!([l, r])));
        all_fill(&mut s);
    }

    /// Empty because it was covered, which says nothing of what it takes once it is on top.
    #[test]
    fn an_empty_pour_moved_to_the_top_blocks_what_it_covers() {
        let mut s = bare();
        let small = pour(&mut s, "VCC", "top", [20, 10], 10, 10);
        let (under, beside) = (pour(&mut s, "VIN", "top", [17, 5], 10, 20), pour(&mut s, "SIG", "top", [27, 5], 8, 20));
        let [l, r] = halves(&mut s);
        s.run("pcb.pour.reorder", json!({"board": 0, "ids": [l, r, under, beside, small]})).unwrap();
        repour(&mut s);
        assert_eq!(area(&list(&mut s), "VIN"), 0.0);
        s.run("pcb.pour.reorder", json!({"board": 0, "ids": [under, beside, small, l, r]})).unwrap();
        // The other one lies inside the right half, which goes after it anyway.
        assert_eq!(list(&mut s)[2]["blocked_by"], json!([under, beside]));
    }

    #[test]
    fn a_new_pour_takes_the_place_its_order_names() {
        let mut s = bare();
        let mut add = |order: u32, x: u32| s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "top", "order": order, "points": [[format!("{x}mm"), "1mm"], [format!("{}mm", x + 4), "1mm"], [format!("{x}mm"), "9mm"]], "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap();
        let (a, b, c, d) = (add(0, 1), add(0, 10), add(1, 20), add(9, 30));
        assert_eq!(list(&mut s).iter().map(|p| (p["id"].as_u64().unwrap(), p["order"].as_u64().unwrap())).collect::<Vec<_>>(), [(b, 0), (c, 1), (a, 2), (d, 9)]);
    }

    /// It keeps a dot of copper over each via and pad of its own net, which is not pouring.
    #[test]
    fn a_covered_pour_with_vias_of_its_own_net_is_blocked_after_a_repour() {
        let mut s = bare();
        for (at, net) in [(["5mm", "5mm"], "GND"), (["22mm", "14mm"], "VCC"), (["27mm", "17mm"], "VCC")] {
            s.run("pcb.place.via", json!({"board": 0, "at": at, "diameter": "0.8mm", "hole": "0.4mm", "net": net})).unwrap();
        }
        let [l, r] = halves(&mut s);
        let v = pour(&mut s, "VCC", "top", [20, 10], 10, 10);
        s.run("pcb.pour.reorder", json!({"board": 0, "ids": [l, r, v]})).unwrap();
        let done = s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        assert!(done["pours"][2]["warning"].as_str().is_some_and(|w| w.contains("will never pour: GND above it")), "{done}");
        assert_eq!(list(&mut s)[2]["blocked_by"], json!([l, r]));
        s.run("pcb.pour.unblock", json!({"board": 0, "id": v})).unwrap();
        all_fill(&mut s);
    }

    #[test]
    fn two_pours_can_block_one_between_them_and_a_gap_in_one_does_not() {
        let mut s = bare();
        let small = pour(&mut s, "VCC", "top", [15, 10], 10, 10);
        let left = pour(&mut s, "GND", "top", [2, 1], 18, 28);
        let right = pour(&mut s, "VIN", "top", [20, 1], 18, 28);
        let l = list(&mut s);
        assert_eq!((order(&mut s), &l[2]["blocked_by"]), (vec![right, left, small], &json!([right, left])));
        s.run("pcb.pour.unblock", json!({"board": 0, "id": small})).unwrap();
        assert_eq!(order(&mut s), [right, small, left]);

        // GND has no copper to join, so it pours nothing and keeps nobody out.
        let mut s = bare();
        s.run("pcb.place.via", json!({"board": 0, "at": ["48mm", "28mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})).unwrap();
        let v = pour(&mut s, "VCC", "top", [2, 1], 38, 27);
        let g = s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "top", "order": 0, "points": [["2mm", "1mm"], ["40mm", "1mm"], ["40mm", "28mm"], ["2mm", "28mm"]]})).unwrap()["id"].as_u64().unwrap();
        s.run("pcb.pour.reorder", json!({"board": 0, "ids": [g, v]})).unwrap();
        repour(&mut s);
        assert!(area(&list(&mut s), "VCC") > 99.0 && list(&mut s)[1].get("blocked_by").is_none());
    }

    #[test]
    fn smallest_first_sorts_each_layer() {
        let mut s = bare();
        let [l, r] = halves(&mut s);
        let bg = pour(&mut s, "GND", "bottom", [2, 1], 38, 28);
        let v = pour(&mut s, "VCC", "top", [20, 10], 10, 10);
        let bv = pour(&mut s, "VCC", "bottom", [37, 10], 5, 5);
        s.run("pcb.pour.reorder", json!({"board": 0, "ids": [l, bg, bv, r, v]})).unwrap();
        assert_eq!(list(&mut s).iter().filter(|p| p.get("blocked_by").is_some()).count(), 1);
        let fills = coppercraft_pour::fills_poured();
        let done = s.run("pcb.pour.smallest_first", json!({"board": 0})).unwrap();
        assert_eq!((&done["order"], coppercraft_pour::fills_poured()), (&json!([v, bv, bg, r, l]), fills));
        all_fill(&mut s);
        s.undo().unwrap();
        s.undo().unwrap();
        assert_eq!(order(&mut s), [l, bg, bv, r, v]);
        assert!(bare().run("pcb.pour.smallest_first", json!({"board": 0})).unwrap_err().to_string().contains("no pours"));
    }

    /// A pour inside another fills first whatever order is asked for, and the answer says so.
    #[test]
    fn an_order_between_nested_pours_does_nothing_and_says_so() {
        let mut s = bare();
        let g = pour(&mut s, "GND", "top", [2, 1], 38, 28);
        let v = pour(&mut s, "VCC", "top", [20, 10], 10, 10);
        // Partly on the outer pour: the order between those two is the user's.
        let p = pour(&mut s, "VIN", "top", [35, 5], 10, 10);
        all_fill(&mut s);
        let l = list(&mut s);
        assert_eq!(l.iter().map(|x| x.get("inside").cloned()).collect::<Vec<_>>(), [None, Some(json!([g])), None], "{l:?}");
        let r = s.run("pcb.pour.reorder", json!({"board": 0, "ids": [g, v, p]})).unwrap();
        assert_eq!((&r["order"], r["notes"].as_array().map(Vec::len)), (&json!([v, g, p]), Some(1)), "{r}");
        let note = r["notes"][0].as_str().unwrap();
        assert!(note.contains("VCC") && note.contains("lies wholly inside GND") && note.contains("does nothing"), "{note}");
        // Only the pair whose order changed is out of date.
        assert_eq!(r["stale_pours"], json!([g, p]), "{r}");
        repour(&mut s);
        let l = list(&mut s);
        assert!(area(&l, "VCC") > 99.0 && area(&l, "VIN") < 60.0, "{l:?}");
        let r = s.run("pcb.pour.reorder", json!({"board": 0, "ids": [p, v, g]})).unwrap();
        assert_eq!((&r["order"], r.get("notes")), (&json!([p, v, g]), None), "{r}");
        repour(&mut s);
        assert!(area(&list(&mut s), "VIN") > 99.0);
        // Inside a pour of its own net the order asked for is the one it gets, with nothing to say.
        let own = pour(&mut s, "GND", "top", [5, 20], 5, 5);
        for ids in [[p, v, g, own], [own, p, v, g]] {
            let r = s.run("pcb.pour.reorder", json!({"board": 0, "ids": ids})).unwrap();
            assert_eq!((&r["order"], r.get("notes")), (&json!(ids), None), "{r}");
            assert!(list(&mut s).iter().all(|x| x["id"] != json!(own) || x.get("inside").is_none()));
        }
    }

    /// A smallest island leaves out smaller pieces; 0 keeps them all, and a size that is no size is refused.
    #[test]
    fn a_smallest_island_leaves_out_small_pieces() {
        let mut s = bare();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "0mm"], ["5mm", "30mm"]], "width": "0.25mm", "net": "SIG"})).unwrap();
        let g = pour(&mut s, "GND", "top", [2, 1], 20, 28);
        let mut islands = |least: Value| {
            s.run("pcb.pour.set", json!({"board": 0, "id": g, "settings": {"remove_islands": false, "min_island_mm2": least}})).map(|_| ())?;
            repour(&mut s);
            Ok::<_, crate::Error>(list(&mut s)[0]["islands"].as_u64().unwrap())
        };
        // About 2.5 x 28 mm left of the track.
        assert_eq!((islands(json!(100)).unwrap(), islands(json!(10)).unwrap(), islands(json!(100)).unwrap(), islands(json!(0)).unwrap()), (1, 2, 1, 2));
        assert!(islands(json!(-1)).is_err());
    }

    #[test]
    fn reorder_refuses_a_partial_or_wrong_list() {
        let (mut s, g, v) = overlapping();
        let e = s.run("pcb.pour.reorder", json!({"board": 0, "ids": [v]})).unwrap_err().to_string();
        assert!(e.contains("leaves out Polygon 1") && e.contains("pcb.pour.list"), "{e}");
        let e = s.run("pcb.pour.reorder", json!({"board": 0, "ids": [v, g, 999]})).unwrap_err().to_string();
        assert!(e.contains("id 999 is not a pour"), "{e}");
        let e = s.run("pcb.pour.reorder", json!({"board": 0, "ids": [v, v, g]})).unwrap_err().to_string();
        assert!(e.contains("listed twice"), "{e}");
    }

    #[test]
    fn repour_takes_a_list_of_ids() {
        let (mut s, g, v) = overlapping();
        let r = s.run("pcb.pour.repour", json!({"board": 0, "ids": [g, v]})).unwrap();
        // In pour order, whatever order they were given in.
        assert_eq!(r["pours"].as_array().unwrap().iter().map(|p| p["id"].as_u64().unwrap()).collect::<Vec<_>>(), [v, g]);
    }

    #[test]
    fn a_pour_on_an_internal_plane_is_listed_and_set_by_its_stack_name() {
        use coppercraft_model::pcb::{Layer, StackKind};
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", {"name": "GND", "kind": "plane"}, {"name": "PWR", "kind": "plane"}, "Bottom Layer"]})).unwrap();
        for (name, n) in [("GND", 0u8), ("PWR", 1u8)] {
            for row in s.project.boards[0].stack.layers.iter_mut().filter(|x| x.kind == StackKind::Plane && x.name == name) {
                row.layer = Some(Layer::Plane(n));
                row.altium = Some(39 + n);
            }
        }
        let id = s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "GND", "points": [["2mm", "2mm"], ["18mm", "2mm"], ["18mm", "12mm"], ["2mm", "12mm"]], "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap();
        let listed = s.run("pcb.pour.list", json!({"board": 0})).unwrap();
        assert_eq!(listed["pours"][0]["layer"], json!("GND"), "{listed}");
        let layer = listed["pours"][0]["layer"].clone();
        let r = s.run("pcb.pour.set", json!({"board": 0, "id": id, "layer": layer})).unwrap();
        assert_eq!(r["id"], json!(id), "{r}");
    }
}
