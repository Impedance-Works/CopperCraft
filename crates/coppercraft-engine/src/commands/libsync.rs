//! Library > Update From Libraries and Where Used: show what changed in a library part since a
//! design took its copy, apply it with a preview first, and list where a part is used.

use crate::{Command, Error, Session, params};
use coppercraft_model::{pcb, sch};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&UPDATE_SYMBOLS, &WHERE_USED]
}

/// What differs between a placed symbol and the library's: pins added, removed or changed (by pin
/// number) and graphics. None when they match.
pub(super) fn symbol_changes(old: &sch::Symbol, new: &sch::Symbol) -> Option<Value> {
    let (mut added, mut removed, mut changed) = (vec![], vec![], vec![]);
    for n in &new.pins {
        match old.pins.iter().find(|p| p.number == n.number) {
            None => added.push(json!(format!("{} ({})", n.number, n.name))),
            Some(o) if o != n => {
                let mut what = vec![];
                if o.name != n.name { what.push(format!("name {} -> {}", o.name, n.name)) }
                if o.at != n.at || o.length != n.length || o.angle != n.angle { what.push("moved".to_string()) }
                if o.electrical != n.electrical { what.push(format!("type {:?} -> {:?}", o.electrical, n.electrical)) }
                if o.hidden != n.hidden { what.push("visibility".to_string()) }
                if o.hide_number != n.hide_number { what.push("number visibility".to_string()) }
                if o.hide_name != n.hide_name { what.push("name visibility".to_string()) }
                if what.is_empty() { what.push("other".to_string()) }
                changed.push(json!({"pin": n.number, "changes": what}));
            }
            _ => {}
        }
    }
    for o in &old.pins {
        if !new.pins.iter().any(|n| n.number == o.number) {
            removed.push(json!(format!("{} ({})", o.number, o.name)));
        }
    }
    let graphics = !same_content(&old.shapes, new.shapes.clone());
    if added.is_empty() && removed.is_empty() && changed.is_empty() && !graphics {
        return None;
    }
    Some(json!({"pins_added": added, "pins_removed": removed, "pins_changed": changed, "graphics_changed": graphics}))
}

/// The library part a schematic component uses: its library reference, or the part made for its
/// library reference and footprint together (a KiCad symbol placed with several footprints).
fn part_of<'a>(s: &'a Session, c: &sch::Component) -> Option<&'a coppercraft_parts::Part> {
    if let Some(p) = s.library.get(&c.lib_ref) {
        return Some(p);
    }
    let fp = c.footprints.first()?;
    s.library.get(&format!("{}-{fp}", c.lib_ref))
}

/// The silk, courtyard, copper shapes and text of a footprint, without nets. The designator and
/// comment texts are left out: they are the component's, and move and rename with it. `skip` names
/// the items that are the component's own callout lines, which a reload keeps.
fn graphics(f: &pcb::Footprint, c: &pcb::Component, skip: &[coppercraft_model::Id]) -> Vec<pcb::Kind> {
    let own = |t: &str| {
        t.eq_ignore_ascii_case(".Designator") || t.eq_ignore_ascii_case(".Comment") || t == c.designator
            || c.params.iter().any(|p| (p.name.eq_ignore_ascii_case("Comment") || p.name.eq_ignore_ascii_case("Value")) && p.value == t)
    };
    f.items.iter().filter_map(|i| {
        if skip.contains(&i.id) { return None }
        match &i.kind {
            pcb::Kind::Pad(_) => None,
            pcb::Kind::Text(t) if own(&t.text) => None,
            pcb::Kind::Pour(p) => Some(pcb::Kind::Pour(pcb::Pour { net: None, fill: Default::default(), poured: 0, ..p.clone() })),
            k => Some(k.clone()),
        }
    }).collect()
}

/// "paste expansion 0.05 to -0.1 mm" from one change of `fp_saving::pad_changes`.
fn change_text((what, was, now): &(&'static str, Option<String>, String)) -> String {
    let tidy = |text: &str| -> String {
        if let Some(v) = text.strip_suffix(" mm").and_then(|x| x.trim().parse::<f64>().ok()) {
            return format!("{} mm", if v == 0.0 { 0.0 } else { v });
        }
        text.to_string()
    };
    let now = tidy(now);
    match was {
        Some(was) => {
            let was = tidy(was);
            let was = if now.ends_with(" mm") { was.strip_suffix(" mm").unwrap_or(was.as_str()).to_string() } else { was };
            format!("{what} {was} to {now}")
        }
        None => format!("{what} {now}"),
    }
}

/// Do the two hold the same content, in any order?
fn same_content<T: PartialEq>(a: &[T], mut b: Vec<T>) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.iter().position(|y| y == x).map(|i| b.swap_remove(i)).is_some())
}

/// Does the board part have other pads than the library part?
pub(super) fn pads_differ(b: &pcb::Board, c: &pcb::Component, part: &coppercraft_parts::Part) -> bool {
    footprint_changes(b, c, part).is_some_and(|d| ["pads_added", "pads_removed", "pads_changed"].iter().any(|k| d[*k].as_array().is_some_and(|a| !a.is_empty())))
}

/// What differs between a placed footprint and the library's: pads added, removed or changed (by
/// pad name, ignoring nets), silk and other graphics, and body outlines or heights. None when
/// they match. Footprints are held top side up, so the side a part is on does not matter.
pub(super) fn footprint_changes(b: &pcb::Board, c: &pcb::Component, part: &coppercraft_parts::Part) -> Option<Value> {
    let old = &c.footprint;
    let model_to_embed = model_missing(part, old);
    // The library part as the board holds it: a model brings a body when the footprint has none.
    let mut new = part.footprint.clone();
    // A footprint the board cannot take compares as it is; updating then says why.
    let _ = super::stackup::onto_board(&mut new, b);
    if embeddable(part) && old.bodies.iter().any(|b| b.model.is_some()) {
        super::part_3d::carrier(&mut new);
    }
    let new = &new;
    let pads = |f: &pcb::Footprint| -> Vec<pcb::Pad> {
        f.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { let mut p = p.clone(); p.net = None; Some(p) } else { None }).collect()
    };
    let (po, pn) = (pads(old), pads(new));
    let name = |p: &pcb::Pad| p.name.clone();
    let added: Vec<String> = pn.iter().filter(|n| !po.iter().any(|o| o.name == n.name)).map(name).collect();
    let removed: Vec<String> = po.iter().filter(|o| !pn.iter().any(|n| n.name == o.name)).map(name).collect();
    // Pads of one number are compared as a group: a SOT-223's tab repeats a number.
    let mut changed: Vec<Value> = vec![];
    for (i, first) in pn.iter().enumerate() {
        if pn[..i].iter().any(|p| p.name == first.name) {
            continue;
        }
        let mut was: Vec<&pcb::Pad> = po.iter().filter(|o| o.name == first.name).collect();
        let now: Vec<&pcb::Pad> = pn.iter().filter(|n| n.name == first.name).collect();
        if was.is_empty() {
            continue; // added
        }
        let count = was.len() != now.len();
        let new_only: Vec<&pcb::Pad> = now.into_iter().filter(|n| was.iter().position(|o| o == n).map(|k| was.swap_remove(k)).is_none()).collect();
        if !count && new_only.is_empty() {
            continue;
        }
        let mut what: Vec<String> = vec![];
        let mut details: Vec<String> = vec![];
        if let (Some(n), Some(o)) = (new_only.first(), was.first()) {
            if o.size != n.size { what.push("shape or size".into()) }
            details.extend(super::fp_saving::pad_changes(o, n).iter().map(change_text));
            if what.is_empty() { what.extend(details.iter().cloned()); }
            if what.is_empty() { what.push("other".into()) }
        }
        if count { what.push("count".into()) }
        changed.push(json!({"pad": first.name, "changes": what, "details": details}));
    }
    let strip = |f: &pcb::Footprint| f.bodies.iter().cloned().map(|mut b| { b.model = None; b.file.clear(); b.origin = None; b }).collect::<Vec<_>>();
    let bodies = strip(old) != strip(new);
    let callouts: Vec<coppercraft_model::Id> = super::silk::callout::lines(c).map(|i| i.id).collect();
    let drawn = !same_content(&graphics(old, c, &callouts), graphics(new, c, &[]));
    if added.is_empty() && removed.is_empty() && changed.is_empty() && !drawn && !bodies && !model_to_embed {
        return None;
    }
    Some(json!({"pads_added": added, "pads_removed": removed, "pads_changed": changed, "graphics_changed": drawn, "bodies_changed": bodies, "model_added": model_to_embed}))
}

/// Has the part a model that goes into the board? A `${VAR}` path (the built-in parts' KiCad
/// models) is never embedded.
fn embeddable(part: &coppercraft_parts::Part) -> bool {
    !part.model3d.is_empty() && !part.model3d.starts_with("${")
}

/// Does the library part carry a 3D model the board footprint does not have yet?
pub(super) fn model_missing(part: &coppercraft_parts::Part, on_board: &pcb::Footprint) -> bool {
    let named = part.footprint.bodies.iter().filter(|b| !b.file.is_empty()).count();
    // A `${VAR}` model of its own is on the board only when a body places one.
    let own = embeddable(part) || (!part.model3d.is_empty() && (named > 0 || part.footprint.bodies.iter().any(|b| b.placement.is_some())));
    on_board.bodies.iter().filter(|b| b.has_model()).count() < usize::from(own) + named
}

/// Pin numbers that sit in each other's places on the sheet and in the library, as after a pin
/// swap carried back from the board. A swap changes a pin's number, name and type but not where
/// it sits, so places are matched by position, length and angle; pins a redraw moved, turned or
/// mirrored are not swaps.
fn swapped_pins(old: &sch::Symbol, new: &sch::Symbol) -> Vec<String> {
    let place = |p: &sch::Pin| (p.at.x, p.at.y, p.length, p.angle.to_bits());
    let (mut po, mut pn) = (std::collections::BTreeMap::<_, Vec<&sch::Pin>>::new(), std::collections::BTreeMap::<_, Vec<&sch::Pin>>::new());
    for p in &old.pins {
        po.entry(place(p)).or_default().push(p);
    }
    for p in &new.pins {
        pn.entry(place(p)).or_default().push(p);
    }
    let mut moved: Vec<(&str, &str)> = vec![];
    for (key, o) in &po {
        let Some(n) = pn.get(key) else { continue };
        if let ([a], [b]) = (o.as_slice(), n.as_slice())
            && a.number != b.number
        {
            moved.push((a.number.as_str(), b.number.as_str()));
        }
    }
    // Only an exchange of numbers, not pins that were added, removed or moved.
    let mut was: Vec<String> = moved.iter().map(|m| m.0.to_string()).collect();
    let mut is: Vec<String> = moved.iter().map(|m| m.1.to_string()).collect();
    was.sort();
    is.sort();
    if was == is { was } else { vec![] }
}

#[derive(Deserialize)]
struct U {
    designators: Option<Vec<String>>,
    #[serde(default)]
    apply: bool,
    #[serde(default)]
    allow_pin_changes: bool,
}

cmd!(UPDATE_SYMBOLS, "library.update_symbols", "Update Symbols From Libraries", "Bring schematic components up to date with their library parts (Tools > Update From Libraries). Each component keeps its own copy of the symbol, so editing the part does not change the sheets by itself. Without `apply` this only lists what would change per component (`pins_added`, `pins_removed`, `pins_changed`, `graphics_changed`, `description_changed`, `units_changed`, and the `part` and `library` it comes from); with `apply: true` the symbol, unit count and description are replaced. Position, designator and parameters stay. Refused, naming the pins, when a pin number the sheet may have wired is removed, or when pins have exchanged places against the library (as after sch.update_from_pcb carries back a board pin swap; a moved, turned or mirrored pin is not a swap), unless `allow_pin_changes: true`. A moved pin leaves its wire where it was: run sch.check (ERC) afterwards. `designators` limits it; the default is every component whose part is in the library.", edits: true,
    example: json!({"designators": ["R1"], "apply": false}),
    run: |s, v| {
        let a: U = params("library.update_symbols", v)?;
        let mut report = vec![];
        let (mut current, mut missing) = (0, vec![]);
        let mut blocked = vec![];
        let mut todo: Vec<(usize, usize, sch::Symbol, u32, String)> = vec![];
        for (si, sh) in s.project.sheets.iter().enumerate() {
            for (ii, it) in sh.items.iter().enumerate() {
                let sch::Kind::Component(c) = &it.kind else { continue };
                if a.designators.as_ref().is_some_and(|d| !d.contains(&c.designator)) { continue }
                let Some(part) = part_of(s, c) else {
                    if !missing.contains(&c.lib_ref) { missing.push(c.lib_ref.clone()) }
                    continue;
                };
                let new = part.unit(c.part.max(1));
                let ch = symbol_changes(&c.symbol, &new);
                if ch.is_none() && c.part_count == part.unit_count() && c.description == part.description {
                    current += 1;
                    continue;
                }
                let mut e = ch.unwrap_or_else(|| json!({}));
                if let Some(rm) = e.get("pins_removed").and_then(Value::as_array).filter(|r| !r.is_empty()) {
                    blocked.push(format!("{} loses pin {}", c.designator, rm.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")));
                }
                let swapped = swapped_pins(&c.symbol, &new);
                if !swapped.is_empty() {
                    blocked.push(format!("{} has pins {} in each other's places compared with the library (a pin swap carried back from the board, or the library renumbered them), which updating would undo", c.designator, swapped.join(", ")));
                    e["pins_swapped"] = json!(swapped);
                }
                e["designator"] = json!(c.designator);
                e["part"] = json!(part.id);
                e["library"] = json!(s.part_source(&part.id));
                e["description_changed"] = json!(c.description != part.description);
                e["units_changed"] = json!(c.part_count != part.unit_count());
                e["sheet"] = json!(sh.name);
                if e.get("pins_changed").and_then(Value::as_array).is_some_and(|p| p.iter().any(|x| x["changes"].as_array().is_some_and(|w| w.iter().any(|y| y == "moved")))) {
                    e["note"] = json!("a moved pin leaves its wire where it was; check the wiring after applying");
                }
                report.push(e);
                todo.push((si, ii, new, part.unit_count(), part.description.clone()));
            }
        }
        if let Some(d) = a.designators.as_ref().and_then(|d| d.iter().find(|d| !s.project.sheets.iter().flat_map(|sh| &sh.items).any(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == **d)))) {
            return Err(super::channels::no_component(&s.project, d, &format!("no component {d} in the schematic")));
        }
        let applied = a.apply && !todo.is_empty();
        if a.apply && !blocked.is_empty() && !a.allow_pin_changes {
            return Err(Error::Refused(format!("{}: updating would change the wiring. Preview with apply false, then fix the part, leave those out with `designators`, or pass allow_pin_changes: true to update anyway", blocked.join("; "))));
        }
        if applied {
            for (si, ii, sym, n, desc) in todo {
                if let sch::Kind::Component(c) = &mut s.project.sheets[si].items[ii].kind {
                    c.symbol = sym;
                    c.part_count = n;
                    c.description = desc;
                }
            }
        }
        Ok(json!({"applied": applied, "changes": report, "count": report.len(), "up_to_date": current, "missing_parts": missing,
            "next": if applied { "run sch.check to see wires left on moved pins" } else if report.is_empty() { "nothing to update" } else { "library.update_symbols {\"apply\": true} applies these" }}))
    });

#[derive(Deserialize)]
struct W {
    part: Option<String>,
    footprint: Option<String>,
}

cmd!(WHERE_USED, "library.where_used", "Where Used", "List where a library part or footprint is used in this project: the schematic components (`part`, matched by library reference, with whether each symbol is `current` against the library) and the board components (matched by footprint name or by the schematic part, with whether each footprint is `current`: null when it is not known which of several footprints of that name it is), plus the library parts that share the footprint. Give `part` (a part id) or `footprint` (a footprint name). Use it before editing a part, then library.update_symbols and pcb.tools.update_from_library to push the change.", edits: false, effect: Reads,
    example: json!({"part": "RES-0603"}),
    run: |s, v| {
        let a: W = params("library.where_used", v)?;
        let part = match (&a.part, &a.footprint) {
            (Some(_), Some(_)) | (None, None) => return Err(Error::Refused("give `part` or `footprint`, one of them".into())),
            (Some(id), _) => Some(s.library.get(id).cloned().ok_or_else(|| Error::Refused(format!("no part `{id}` in the library (try library.search)")))?),
            _ => None,
        };
        let fp_name = a.footprint.clone().or_else(|| part.as_ref().map(|p| p.footprint.name.clone())).unwrap_or_default();
        // Each is judged against its own footprint in the library: others can have its name.
        let behind = super::libupdate::sheet_parts(s);
        let mut sheets = vec![];
        let mut designators = vec![];
        for sh in &s.project.sheets {
            for it in &sh.items {
                let sch::Kind::Component(c) = &it.kind else { continue };
                let hit = match &part {
                    Some(p) => s.library.refers_to(&c.lib_ref, &p.id),
                    None => c.footprints.iter().any(|f| f.eq_ignore_ascii_case(&fp_name)),
                };
                if !hit { continue }
                let current = part_of(s, c).map(|p| symbol_changes(&c.symbol, &p.unit(c.part.max(1))).is_none() && c.part_count == p.unit_count() && c.description == p.description);
                sheets.push(json!({"designator": c.designator, "sheet": sh.name, "lib_ref": c.lib_ref, "symbol_current": current}));
                designators.push((c.designator.clone(), c.unique_id.clone()));
            }
        }
        let mut boards = vec![];
        for (bi, b) in s.project.boards.iter().enumerate() {
            for c in &b.components {
                let linked = designators.iter().any(|(d, u)| *d == c.designator || (!u.is_empty() && *u == c.unique_id));
                let named = c.footprint.name.eq_ignore_ascii_case(&fp_name);
                if !(linked && part.is_some() || named) { continue }
                let from = super::libupdate::source(s, behind.get(&c.designator), &c.footprint.name).ok().flatten();
                if !linked && let (Some(p), Some(q)) = (&part, from) && !super::choosefp::same_pads(&p.footprint, &q.footprint) { continue }
                let current = from.map(|p| footprint_changes(b, c, p).is_none());
                boards.push(json!({"designator": c.designator, "board": bi, "footprint": c.footprint.name, "footprint_current": current}));
            }
        }
        let shared: Vec<&str> = s.library.parts.iter().filter(|p| p.footprint.name.eq_ignore_ascii_case(&fp_name) && part.as_ref().is_none_or(|q| super::choosefp::same_pads(&p.footprint, &q.footprint))).map(|p| p.id.as_str()).collect();
        let stale = sheets.iter().filter(|x| x["symbol_current"] == json!(false)).count() + boards.iter().filter(|x| x["footprint_current"] == json!(false)).count();
        Ok(json!({"part": part.as_ref().map(|p| p.id.as_str()), "footprint": fp_name, "schematic": sheets, "board": boards, "library_parts_with_footprint": shared, "out_of_date": stale,
            "next": if stale > 0 { "library.update_symbols and pcb.tools.update_from_library preview and apply the changes" } else { "everything placed matches the library" }}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    fn placed() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["600mil", "2100mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s
    }

    #[test]
    fn pads_sharing_a_number_are_compared_as_a_group() {
        use coppercraft_model::pcb;
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "SOT-223", "at": ["600mil", "2100mil"], "designator": "U1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let part = s.library.get("SOT-223").unwrap().clone();
        let board = s.project.boards[0].clone();
        let placed = &board.components[0];
        let twos: Vec<usize> = placed.footprint.items.iter().enumerate().filter_map(|(i, x)| matches!(&x.kind, pcb::Kind::Pad(p) if p.name == "2").then_some(i)).collect();
        assert!(twos.len() > 1, "SOT-223 repeats pad 2");
        assert_eq!(super::footprint_changes(&board, placed, &part), None);
        for &i in &twos {
            let mut c = (**placed).clone();
            if let pcb::Kind::Pad(p) = &mut c.footprint.items[i].kind {
                p.size.x += 100_000;
            }
            let d = super::footprint_changes(&board, &c, &part).unwrap();
            assert_eq!(d["pads_changed"][0]["pad"], json!("2"), "{d}");
            assert_eq!(d["pads_changed"][0]["changes"], json!(["shape or size"]), "{d}");
            assert_eq!(d["pads_changed"][0]["details"].as_array().unwrap().len(), 1, "{d}");
            c.footprint.items.remove(i);
            let d = super::footprint_changes(&board, &c, &part).unwrap();
            assert_eq!(d["pads_changed"], json!([{"pad": "2", "changes": ["count"], "details": []}]), "{d}");
        }
    }

    #[test]
    fn footprint_comparison_ignores_ids_order_and_import_origins() {
        let s = placed();
        let mut part = s.library.get("RES-0603").unwrap().clone();
        let board = s.project.boards[0].clone();
        let mut c = board.components[0].clone();
        c.footprint.items.reverse();
        for (i, item) in c.footprint.items.iter_mut().enumerate() {
            item.id = coppercraft_model::Id(9000 + i as u64);
        }
        assert_eq!(super::footprint_changes(&board, &c, &part), None, "item ids and pad order are not differences");
        let body = coppercraft_model::pcb::Body::for_model(
            vec![coppercraft_model::geom::pt(0, 0), coppercraft_model::geom::pt(1_000_000, 0), coppercraft_model::geom::pt(0, 1_000_000)],
            None,
        );
        part.footprint.bodies.push(body.clone());
        let mut placed_body = body;
        placed_body.origin = Some(coppercraft_model::Origin { file: "Board.PcbDoc".into(), stream: "Body".into(), index: 3 });
        c.footprint.bodies.push(placed_body);
        assert_eq!(super::footprint_changes(&board, &c, &part), None, "an import origin is not a body difference");
        let mut changed = c.clone();
        changed.footprint.bodies[0].height = 1_000_000;
        assert_eq!(super::footprint_changes(&board, &changed, &part).unwrap()["bodies_changed"], json!(true));
    }

    #[test]
    fn symbol_comparison_ignores_shape_order() {
        let s = placed();
        let mut sym = s.project.sch_components().next().unwrap().1.symbol.clone();
        let line = |a, b| coppercraft_model::sch::Shape::Line { a: coppercraft_model::geom::pt(a, 0), b: coppercraft_model::geom::pt(b, 0), width: 10 };
        sym.shapes = vec![line(0, 2), line(1, 3)];
        let mut swapped = sym.clone();
        swapped.shapes.reverse();
        assert_eq!(super::symbol_changes(&sym, &swapped), None);
    }

    #[test]
    fn a_changed_library_part_is_previewed_then_pushed_into_the_design() {
        let mut s = placed();
        let r = s.run("library.where_used", json!({"part": "RES-0603"})).unwrap();
        assert_eq!(r["schematic"].as_array().unwrap().len(), 1, "{r}");
        assert_eq!(r["out_of_date"], 0, "{r}");
        // The library moves on: a pin is renamed and the footprint loses a pad.
        let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
        lib.symbol.pins[0].name = "A".into();
        lib.units.clear();
        let gone = lib.footprint.items.iter().position(|i| matches!(&i.kind, coppercraft_model::pcb::Kind::Pad(p) if p.name == "2")).unwrap();
        lib.footprint.items.remove(gone);
        let w = s.run("library.where_used", json!({"part": "RES-0603"})).unwrap();
        assert_eq!(w["out_of_date"], 2, "{w}");
        let p = s.run("library.update_symbols", json!({})).unwrap();
        assert_eq!(p["applied"], false);
        assert_eq!(p["count"], 1, "{p}");
        assert!(p["changes"][0]["pins_changed"][0]["changes"][0].as_str().unwrap().ends_with("-> A"), "{p}");
        let a = s.run("library.update_symbols", json!({"apply": true})).unwrap();
        assert_eq!(a["applied"], true);
        assert_eq!(s.run("library.update_symbols", json!({})).unwrap()["count"], 0);
        let b = s.run("pcb.tools.update_from_library", json!({})).unwrap();
        assert_eq!(b["applied"], false);
        assert_eq!(b["changes"][0]["pads_removed"], json!(["2"]), "{b}");
        let b = s.run("pcb.tools.update_from_library", json!({"apply": true})).unwrap();
        assert_eq!(b["applied"], true);
        assert_eq!(s.run("pcb.tools.update_from_library", json!({})).unwrap()["count"], 0);
    }

    #[test]
    fn a_silkscreen_only_change_is_found_and_applied_on_either_side() {
        for layer in ["top", "bottom"] {
            let mut s = placed();
            s.run("pcb.component.set", json!({"designator": "R1", "layer": layer, "rotation": 90})).unwrap();
            // Moving the designator is the component's own business, not a library change.
            s.run("pcb.text.move", json!({"designator": "R1", "dx": "1mm"})).unwrap();
            let text = |s: &Session| s.project.boards[0].components[0].footprint.items.iter().find_map(|i| match &i.kind { coppercraft_model::pcb::Kind::Text(t) if t.text == "R1" => Some(t.clone()), _ => None }).unwrap();
            let placed_text = text(&s);
            let r = s.run("pcb.tools.update_from_library", json!({})).unwrap();
            assert_eq!(r["count"], 0, "{layer}: {r}");
            let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
            let kind = coppercraft_model::pcb::Kind::Track { layer: coppercraft_model::pcb::Layer::TopOverlay, a: coppercraft_model::geom::pt(0, 0), b: coppercraft_model::geom::pt(1_000_000, 0), width: 150_000 };
            lib.footprint.items.push(coppercraft_model::pcb::Item { id: coppercraft_model::Id(9999), origin: None, net: None, kind });
            let r = s.run("pcb.tools.update_from_library", json!({})).unwrap();
            assert_eq!((&r["count"], &r["changes"][0]["graphics_changed"], &r["changes"][0]["pads_changed"]), (&json!(1), &json!(true), &json!([])), "{layer}: {r}");
            let w = s.run("library.where_used", json!({"part": "RES-0603"})).unwrap();
            assert_eq!(w["board"][0]["footprint_current"], false, "{w}");
            assert_eq!(s.run("pcb.tools.update_from_library", json!({"apply": true})).unwrap()["applied"], true);
            let r = s.run("pcb.tools.update_from_library", json!({})).unwrap();
            assert_eq!(r["count"], 0, "{layer}: {r}");
            assert_eq!(s.project.boards[0].components[0].placement.mirror, layer == "bottom");
            assert_eq!(text(&s), placed_text, "{layer}: applying keeps the designator where the user put it");
        }
    }

    #[test]
    fn a_refused_update_changes_nothing_and_one_undo_takes_an_update_back() {
        let mut s = placed();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "2100mil"], "designator": "R2"})).unwrap();
        let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
        lib.symbol.pins.truncate(1);
        lib.units.clear();
        let before = s.project.clone();
        assert!(s.run("library.update_symbols", json!({"apply": true})).is_err());
        assert_eq!(s.project, before);
        let r = s.run("library.update_symbols", json!({"apply": true, "allow_pin_changes": true})).unwrap();
        assert_eq!(r["count"], 2, "{r}");
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
    }

    #[test]
    fn the_preview_names_the_library_and_apply_does_what_it_lists() {
        let mut s = placed();
        let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
        lib.description = "another".into();
        let w = s.run("library.where_used", json!({"part": "RES-0603"})).unwrap();
        assert_eq!((&w["schematic"][0]["symbol_current"], &w["out_of_date"]), (&json!(false), &json!(1)), "{w}");
        let (before, undo) = (s.project.clone(), s.undo.len());
        let p = s.run("library.update_symbols", json!({})).unwrap();
        assert_eq!((&s.project, s.undo.len()), (&before, undo), "a preview changes nothing");
        let e = &p["changes"][0];
        assert_eq!((&e["library"], &e["description_changed"], &e["units_changed"], &e["graphics_changed"]), (&json!("Built-in"), &json!(true), &json!(false), &json!(null)), "{p}");
        let a = s.run("library.update_symbols", json!({"apply": true})).unwrap();
        assert_eq!(a["changes"], p["changes"]);
        assert_eq!(s.undo.len(), undo + 1);
        let w = s.run("library.where_used", json!({"part": "RES-0603"})).unwrap();
        assert_eq!((&w["schematic"][0]["symbol_current"], &w["out_of_date"]), (&json!(true), &json!(0)), "{w}");
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
    }

    #[test]
    fn a_pin_display_change_is_reported_with_a_reason() {
        let mut s = placed();
        let number = {
            let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
            lib.symbol.pins[0].hide_number ^= true;
            lib.symbol.pins[0].number.clone()
        };
        let p = s.run("library.update_symbols", json!({})).unwrap();
        assert_eq!(p["changes"][0]["pins_changed"], json!([{"pin": number, "changes": ["number visibility"]}]), "{p}");
    }

    #[test]
    fn removing_a_pin_is_refused_until_allowed() {
        let mut s = placed();
        let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
        lib.symbol.pins.truncate(1);
        let e = s.run("library.update_symbols", json!({"apply": true})).unwrap_err().to_string();
        assert!(e.contains("R1 loses pin"), "{e}");
        assert!(s.run("library.update_symbols", json!({"apply": true, "allow_pin_changes": true})).is_ok());
        assert!(s.run("library.where_used", json!({})).is_err());
    }

    fn symbol_with(pins: &[(&str, i64, i64, f64)]) -> coppercraft_model::sch::Symbol {
        let base = crate::session();
        let template = base.library.get("RES-0603").unwrap().symbol.pins[0].clone();
        let mut s = coppercraft_model::sch::Symbol::default();
        for &(number, x, y, angle) in pins {
            s.pins.push(coppercraft_model::sch::Pin {
                number: number.into(),
                name: number.into(),
                at: coppercraft_model::geom::pt(x, y),
                length: 1_000_000,
                angle,
                ..template.clone()
            });
        }
        s
    }

    #[test]
    fn a_symbol_moved_turned_mirrored_or_renamed_is_not_a_pin_swap() {
        let old = symbol_with(&[("1", 3, 0, 0.0), ("2", 0, 2, 90.0), ("3", -1, 0, 180.0), ("4", 0, -4, 270.0)]);
        let mut turned = old.clone();
        for p in &mut turned.pins {
            p.at = coppercraft_model::geom::pt(-p.at.y, p.at.x);
            p.angle = (p.angle + 90.0).rem_euclid(360.0);
        }
        assert_eq!(super::swapped_pins(&old, &turned), Vec::<String>::new());
        let mut mirrored = old.clone();
        for p in &mut mirrored.pins {
            p.at = coppercraft_model::geom::pt(-p.at.x, p.at.y);
            p.angle = (180.0 - p.angle).rem_euclid(360.0);
        }
        assert_eq!(super::swapped_pins(&old, &mirrored), Vec::<String>::new());
        let mut moved = old.clone();
        moved.pins[0].at.y = 5;
        assert_eq!(super::swapped_pins(&old, &moved), Vec::<String>::new());
        let mut renamed = old.clone();
        renamed.pins[0].name = "SIG".into();
        assert_eq!(super::swapped_pins(&old, &renamed), Vec::<String>::new());
    }

    #[test]
    fn pins_that_exchanged_places_are_still_a_pin_swap() {
        let library = symbol_with(&[("1", 3, 0, 0.0), ("2", -1, 0, 180.0)]);
        let mut placed = library.clone();
        placed.pins[0].number = "2".into();
        placed.pins[1].number = "1".into();
        assert_eq!(super::swapped_pins(&placed, &library), vec!["1".to_string(), "2".to_string()]);
    }

    #[test]
    fn moving_pins_in_a_redrawn_symbol_is_not_a_pin_swap() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "USB-C-RECEPTACLE-16P", "at": ["600mil", "2100mil"], "designator": "J1"})).unwrap();
        let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "USB-C-RECEPTACLE-16P").unwrap();
        let min = lib.symbol.pins.iter().filter(|p| p.angle == 180.0).map(|p| p.at.y).min().unwrap();
        let moved = lib.symbol.pins.iter_mut().find(|p| p.angle == 180.0).unwrap();
        moved.at.y = min - 123_456;
        let p = s.run("library.update_symbols", json!({"designators": ["J1"]})).unwrap();
        assert_eq!(p["count"], 1, "{p}");
        assert!(p["changes"][0].get("pins_swapped").is_none(), "{p}");
    }

    #[test]
    fn pad_differences_are_named_with_old_and_new_values() {
        use coppercraft_model::pcb;
        let s = placed();
        let board = s.project.boards[0].clone();
        let base = s.library.get("RES-0603").unwrap().clone();
        let change = |edit: &dyn Fn(&mut pcb::Pad)| {
            let mut part = base.clone();
            for i in &mut part.footprint.items {
                if let pcb::Kind::Pad(pad) = &mut i.kind && pad.name == "1" {
                    (*edit)(pad);
                }
            }
            let d = super::footprint_changes(&board, &board.components[0], &part).unwrap();
            let changed = d["pads_changed"].as_array().unwrap();
            assert_eq!(changed.len(), 1, "{d}");
            assert_eq!(changed[0]["pad"], json!("1"), "{d}");
            let details: Vec<String> = changed[0]["details"].as_array().unwrap().iter().filter_map(|x| x.as_str().map(String::from)).collect();
            assert_eq!(details.len(), 1, "{d}");
            details[0].clone()
        };
        assert_eq!(change(&|p: &mut pcb::Pad| p.expansion.paste = Some(-100_000)), "paste expansion by the rule to -0.1 mm");
        assert_eq!(change(&|p: &mut pcb::Pad| p.at.x += 2_000), "position moved 0.002 mm right");
        assert_eq!(change(&|p: &mut pcb::Pad| p.expansion.mask = Some(-50_000)), "solder mask expansion by the rule to -0.05 mm");
        assert_eq!(change(&|p: &mut pcb::Pad| p.shape = pcb::PadShape::RoundRect(50)), "corner radius 25% to 50%");
        assert_eq!(change(&|p: &mut pcb::Pad| p.hole = Some(pcb::Hole { diameter: 800_000, slot: None, plated: true })), "hole diameter none to 0.8 mm");
        // Plating on its own: the board and the library have the same hole but for that.
        let mut board_hole = board.clone();
        let mut part_hole = base.clone();
        for (f, plated) in [(&mut board_hole.components[0].footprint, true), (&mut part_hole.footprint, false)] {
            for i in &mut f.items {
                if let pcb::Kind::Pad(pad) = &mut i.kind && pad.name == "1" {
                    pad.hole = Some(pcb::Hole { diameter: 800_000, slot: None, plated });
                }
            }
        }
        let d = super::footprint_changes(&board_hole, &board_hole.components[0], &part_hole).unwrap();
        assert_eq!(d["pads_changed"][0]["details"], json!(["plating plated to not plated"]), "{d}");
    }

    #[test]
    fn every_built_in_part_matches_the_board_after_an_update() {
        for p in coppercraft_parts::builtin() {
            let mut s = crate::session();
            s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
            if s.run("sch.place.part", json!({"sheet": 0, "part": p.id.clone(), "at": ["600mil", "2100mil"], "designator": "X1"})).is_err() {
                continue;
            }
            s.run("pcb.board.add", json!({"name": "B"})).unwrap();
            s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
            s.run("pcb.update_from_schematic", json!({})).unwrap();
            if s.project.boards[0].components.is_empty() {
                continue;
            }
            let ask = |s: &mut Session| s.run("pcb.tools.update_from_library", json!({})).unwrap()["count"].as_u64().unwrap();
            assert_eq!(ask(&mut s), 0, "{} right after Update PCB", p.id);
            let _ = s.run("pcb.tools.update_from_library", json!({"apply": true})).unwrap();
            let d = s.project.boards[0].components[0].designator.clone();
            s.run("pcb.tools.update_footprint_from_library", json!({"designators": [d]})).unwrap();
            assert_eq!(ask(&mut s), 0, "{} after reloading it", p.id);
        }
    }

    #[test]
    fn a_placed_resistor_stays_current_when_turned_flipped_or_its_text_moved() {
        for (layer, rotation, move_text) in [("top", 0.0, false), ("bottom", 0.0, false), ("top", 90.0, false), ("top", 45.0, false), ("top", 0.0, true)] {
            let mut s = placed();
            s.run("pcb.component.set", json!({"designator": "R1", "layer": layer, "rotation": rotation})).unwrap();
            if move_text {
                s.run("pcb.text.move", json!({"designator": "R1", "dx": "1mm"})).unwrap();
            }
            let ask = |s: &mut Session| s.run("pcb.tools.update_from_library", json!({})).unwrap()["count"].as_u64().unwrap();
            assert_eq!(ask(&mut s), 0, "{layer} {rotation} {move_text}");
            let _ = s.run("pcb.tools.update_from_library", json!({"apply": true})).unwrap();
            s.run("pcb.tools.update_footprint_from_library", json!({"designators": ["R1"]})).unwrap();
            assert_eq!(ask(&mut s), 0, "{layer} {rotation} {move_text} after reloading");
        }
    }

    #[test]
    fn callout_lines_stay_with_the_part_and_are_not_a_library_change() {
        use coppercraft_model::pcb;
        let s = placed();
        let board = s.project.boards[0].clone();
        let mut c = board.components[0].clone();
        let id = coppercraft_model::Id(9001);
        c.footprint.items.push(pcb::Item {
            id,
            origin: None,
            net: None,
            kind: pcb::Kind::Track { layer: pcb::Layer::TopOverlay, a: coppercraft_model::geom::pt(0, 0), b: coppercraft_model::geom::pt(1_000_000, 0), width: 150_000 },
        });
        c.params.push(coppercraft_model::Param { name: "_SilkCallouts".into(), value: serde_json::to_string(&json!([{"lines": [id.0], "texts": []}])).unwrap() });
        let part = s.library.get("RES-0603").unwrap().clone();
        assert_eq!(super::footprint_changes(&board, &c, &part), None);
    }

    #[test]
    fn a_multi_unit_part_does_not_report_pin_swaps_when_a_pin_moves() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        for x in ["1000mil", "3000mil"] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": [x, "1000mil"], "designator": "U1"})).unwrap();
        }
        let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "OPAMP-DUAL-SOIC8").unwrap();
        let min = lib.units[0].pins.iter().filter(|p| p.angle == 180.0).map(|p| p.at.y).min().unwrap();
        let moved = lib.units[0].pins.iter_mut().filter(|p| p.angle == 180.0).find(|p| p.at.y != min).unwrap();
        moved.at.y = min - 123_456;
        let p = s.run("library.update_symbols", json!({"designators": ["U1"]})).unwrap();
        let ch = p["changes"].as_array().unwrap();
        assert!(!ch.is_empty(), "{p}");
        assert!(ch.iter().all(|e| e.get("pins_swapped").is_none()), "{p}");
    }
}
