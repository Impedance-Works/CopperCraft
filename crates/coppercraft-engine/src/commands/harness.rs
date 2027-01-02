//! Signal harnesses: a harness type (SPI = SCK, MOSI, MISO, CS), harness connectors that fan a
//! harness out into named entries, and the thick signal harness drawn between connectors.

pub mod standard;

use super::{Len, P, push_sch, sheet_mut};
use crate::{Command, Error, params, no_params};
use coppercraft_connect::spelling::same;
use coppercraft_model::geom::{mil, pt};
use coppercraft_model::{Id, sch};
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_HARNESS_TYPE, &SCH_HARNESS_TYPES, &SCH_HARNESS_CONNECTOR, &SCH_HARNESS_ENTRY, &SCH_SIGNAL_HARNESS]
}

const PITCH: f64 = 200.0; // mil between entries

fn right() -> sch::Side {
    sch::Side::Right
}

cmd!(SCH_HARNESS_TYPE, "sch.harness.type", "Harness Type", "Define a harness type: a `name` (SPI, I2C, USB) and the `signals` it bundles. Leave `signals` out to take them from a built-in type such as \"HDMI\" or \"SPI\"; the name is matched in any capital letters and `sch.harness.types` lists them. An unknown built-in name is refused with the closest ones and how to define your own. Harness connectors of that type get one entry per signal, and `design.check` warns about entries the type does not list. Defining a name again replaces its signals.", edits: true,
    example: json!({"name": "HDMI"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, signals: Option<Vec<String>> }
        let a: A = params("sch.harness.type", v)?;
        if a.name.trim().is_empty() {
            return Err(Error::Refused("a harness type needs a name and at least one named signal".into()));
        }
        let (name, signals) = match a.signals {
            Some(signals) => {
                if signals.is_empty() || signals.iter().any(|x| x.trim().is_empty()) {
                    return Err(Error::Refused("a harness type needs a name and at least one named signal".into()));
                }
                (a.name, signals)
            }
            None => match standard::find(&a.name) {
                Some(t) => (t.name.to_string(), t.signals()),
                None => {
                    let names = standard::closest(&a.name).iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
                    return Err(Error::Refused(format!("no built-in harness type `{}`: the closest are {names}; give `signals` to define your own, as sch.harness.type {{\"name\": \"{}\", \"signals\": [...]}}, or list the built-in ones with sch.harness.types", a.name, a.name)));
                }
            },
        };
        let t = sch::HarnessType { name, signals };
        match s.project.harness_types.iter_mut().find(|x| x.name == t.name) {
            Some(x) => *x = t,
            None => s.project.harness_types.push(t),
        }
        Ok(json!({"types": s.project.harness_types.len()}))
    });

cmd!(SCH_HARNESS_TYPES, "sch.harness.types", "Harness Types", "List the built-in harness types and the project's own, each with its `signals`, `built_in` and `used` (a connector of that type), and `used` names the types connectors use.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("sch.harness.types", v)?;
        let mut used: Vec<String> = s.project.sheets.iter().flat_map(|sh| sh.items.iter()).filter_map(|i| match &i.kind {
            sch::Kind::HarnessConnector(c) if !c.type_name.trim().is_empty() => Some(c.type_name.clone()),
            _ => None,
        }).collect();
        used.sort();
        used.dedup();
        let mut types = Vec::new();
        let own = &s.project.harness_types;
        // A project type of a built-in's name stands in for it, so each name is listed once.
        for t in standard::TYPES.iter().filter(|t| !own.iter().any(|o| o.name.eq_ignore_ascii_case(t.name))) {
            types.push(json!({"name": t.name, "signals": t.signals, "built_in": true, "used": used.iter().any(|u| u.eq_ignore_ascii_case(t.name))}));
        }
        for t in own {
            let built_in = standard::find(&t.name).is_some_and(|b| b.signals() == t.signals);
            types.push(json!({"name": t.name, "signals": t.signals, "built_in": built_in, "used": used.contains(&t.name)}));
        }
        Ok(json!({"types": types, "used": used}))
    });

cmd!(SCH_HARNESS_CONNECTOR, "sch.place.harness_connector", "Harness Connector", "Place a harness connector of `type` with its top left corner at `at`. It gets one entry per signal of the type (or the names in `entries`). A built-in type such as \"HDMI\" is added to the project when it has no type of that name yet (a project type of that name is kept); otherwise an unknown type with `entries` is defined from them. The signal harness leaves from `side` (default right) and the entries sit on the opposite edge: wire or label a signal there. The result has `exit`, where to end the signal harness, and `entry_points`. Entries of the same name on every connector one signal harness joins are one net.", edits: true,
    example: json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI", "side": "right"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, #[serde(rename = "type")] type_name: String, #[serde(default = "right")] side: sch::Side, size: Option<P>, entries: Option<Vec<String>> }
        let a: A = params("sch.place.harness_connector", v)?;
        if a.type_name.trim().is_empty() { return Err(Error::Refused("give the harness `type` a name, such as \"SPI\"".into())); }
        let given_size = a.size.map(P::pt);
        if let Some(p) = given_size && (p.x <= 0 || p.y <= 0) {
            return Err(Error::Refused("the connector's `size` must be more than 0 both ways".into()));
        }
        let own = &s.project.harness_types;
        let known = own.iter().find(|t| t.name == a.type_name).or_else(|| own.iter().find(|t| t.name.eq_ignore_ascii_case(&a.type_name)));
        // Names that are not all the built-in type's make a type of the person's own.
        let built = standard::find(&a.type_name).filter(|t| a.entries.iter().flatten().all(|e| t.signals.iter().any(|x| same(x, e))));
        let type_name = known.map(|t| t.name.clone()).or_else(|| built.map(|t| t.name.to_string())).unwrap_or_else(|| a.type_name.clone());
        let existing = known.map(|t| t.signals.clone());
        let built = built.map(standard::BuiltIn::signals);
        let (names, define) = match a.entries {
            Some(e) if !e.is_empty() => {
                let define = if existing.is_none() { Some(built.unwrap_or_else(|| e.clone())) } else { None };
                (e, define)
            }
            _ => match (existing, built) {
                (Some(signals), _) => (signals, None),
                (None, Some(signals)) => (signals.clone(), Some(signals)),
                (None, None) => {
                    let names = standard::closest(&a.type_name).iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
                    return Err(Error::Refused(format!("no harness type `{}`: define it with sch.harness.type, give `entries`, or pick a built-in type (the closest are {names}; sch.harness.types lists them)", a.type_name)));
                }
            },
        };
        for (i, n) in names.iter().enumerate() {
            if n.trim().is_empty() { return Err(Error::Refused("each entry needs a name".into())); }
            if names[..i].iter().any(|x| x.eq_ignore_ascii_case(n)) { return Err(Error::Refused(format!("the connector has two entries named {n}"))); }
        }
        if let Some(signals) = define {
            s.project.harness_types.push(sch::HarnessType { name: type_name.clone(), signals });
        }
        let horizontal = matches!(a.side, sch::Side::Left | sch::Side::Right);
        let n = names.len() as f64;
        let size = given_size.unwrap_or_else(|| if horizontal { pt(mil(1000.0), mil(PITCH * (n + 1.0)).max(mil(400.0))) } else { pt(mil(PITCH * (n + 1.0)).max(mil(1000.0)), mil(600.0)) });
        let entries = names.into_iter().enumerate().map(|(i, name)| sch::HarnessEntry { name, offset: mil(PITCH * (i as f64 + 1.0)) }).collect::<Vec<_>>();
        let count = entries.len();
        let c = sch::HarnessConnector { at: a.at.pt(), size, type_name, side: a.side, entries, exit: None };
        let (exit, pts) = (coppercraft_connect::harness::exit_point(&c), c.entries.iter().map(|e| json!({"name": e.name, "at": coppercraft_connect::harness::entry_point(&c, e)})).collect::<Vec<_>>());
        let r = push_sch(s, a.sheet, sch::Kind::HarnessConnector(c))?;
        Ok(json!({"id": r["id"], "entries": count, "exit": exit, "entry_points": pts}))
    });

cmd!(SCH_HARNESS_ENTRY, "sch.place.harness_entry", "Harness Entry", "Add an entry `name` to the harness connector `id` on `sheet`. `offset` runs down the entry edge from the connector's top (or along it from the left edge); it defaults to the next free slot, and the connector grows to fit. A name the harness type does not list is still added, and the result has a `note` naming the type's unused signals.", edits: true,
    example: json!({"sheet": 0, "id": 12, "name": "IRQ"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64, name: String, offset: Option<Len> }
        let a: A = params("sch.place.harness_entry", v)?;
        let offset = {
            let sh = sheet_mut(s, a.sheet)?;
            let at = sh.items.iter().position(|i| i.id == Id(a.id)).ok_or_else(|| Error::Refused(format!("no item {}", a.id)))?;
            let item = &mut sh.items[at];
            let sch::Kind::HarnessConnector(c) = &mut item.kind else { return Err(Error::Refused(format!("item {} is not a harness connector", a.id))) };
            let old_exit = coppercraft_connect::harness::exit_point(c);
            if a.name.trim().is_empty() {
                return Err(Error::Refused("an entry needs a name".into()));
            }
            if c.entries.iter().any(|e| e.name.eq_ignore_ascii_case(&a.name)) {
                return Err(Error::Refused(format!("the connector already has an entry {}", a.name)));
            }
            let along_y = matches!(c.side, sch::Side::Left | sch::Side::Right);
            let offset = a.offset.map_or_else(|| c.entries.iter().map(|e| e.offset).max().unwrap_or(0) + mil(PITCH), |l| l.0);
            let limit = if along_y { c.size.y } else { c.size.x };
            if offset < 0 {
                return Err(Error::Refused("offset cannot be negative".into()));
            }
            if offset > limit - mil(100.0) {
                // Grow to hold it, leaving one more slot of room.
                if along_y { c.size.y = offset + mil(PITCH) } else { c.size.x = offset + mil(PITCH) }
            }
            c.entries.push(sch::HarnessEntry { name: a.name.clone(), offset });
            let new_exit = coppercraft_connect::harness::exit_point(c);
            // Growing moves the exit; a harness that ended on it follows.
            for i in &mut sh.items {
                if let sch::Kind::SignalHarness { points, .. } = &mut i.kind {
                    points.iter_mut().filter(|p| p.distance(old_exit) < 1.0).for_each(|p| *p = new_exit);
                }
            }
            offset
        };
        let connector = s.project.sheets.get(a.sheet).and_then(|sh| sh.items.iter().find(|i| i.id == Id(a.id))).and_then(|i| match &i.kind {
            sch::Kind::HarnessConnector(c) => Some(c),
            _ => None,
        });
        let note = connector.and_then(|c| entry_note(&s.project, c, &a.name));
        let mut out = json!({"offset": offset});
        if let Some(note) = note { out["note"] = json!(note); }
        Ok(out)
    });

cmd!(SCH_SIGNAL_HARNESS, "sch.place.signal_harness", "Signal Harness", "Draw a signal harness (a thick wire) through `points`. Put its ends on the exit edge of two harness connectors (the middle of the edge opposite their entries); every connector it joins shares signals by entry name. `name` names the harness like a net label; a net label, port or sheet entry placed on it does the same, so a harness can cross sheets.", edits: true,
    example: json!({"sheet": 0, "points": [["2000mil", "1600mil"], ["3000mil", "1600mil"]], "name": "SPI0"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, points: Vec<P>, #[serde(default)] name: String }
        let a: A = params("sch.place.signal_harness", v)?;
        if a.points.len() < 2 {
            return Err(Error::Refused("a signal harness needs two points".into()));
        }
        push_sch(s, a.sheet, sch::Kind::SignalHarness { points: a.points.into_iter().map(P::pt).collect(), name: a.name, width: None })
    });

/// Change the harness type of connector `id` on `sheet`: turn it into `asked`'s usual name, add
/// a built-in type the project does not have yet (or define a new own type from the connector's
/// entries), and give the connector the new type's signals as entries, keeping entries whose names
/// the type has. Grows the connector when the new entries need more room.
pub(crate) fn set_connector_type(project: &mut coppercraft_model::Project, sheet: usize, id: u64, asked: &str) -> Result<(), Error> {
    let asked = asked.trim();
    if asked.is_empty() {
        return Err(Error::Refused("give the harness `type` a name, such as \"SPI\"".into()));
    }
    let known = project.harness_types.iter().find(|t| t.name == asked).or_else(|| project.harness_types.iter().find(|t| t.name.eq_ignore_ascii_case(asked))).map(|t| (t.name.clone(), t.signals.clone()));
    let (type_name, signals) = if let Some(known) = known {
        known
    } else if let Some(b) = standard::find(asked) {
        let signals = b.signals();
        project.harness_types.push(sch::HarnessType { name: b.name.to_string(), signals: signals.clone() });
        (b.name.to_string(), signals)
    } else {
        let entries: Vec<String> = project.sheets.get(sheet).and_then(|sh| sh.items.iter().find(|i| i.id == Id(id))).and_then(|i| match &i.kind {
            sch::Kind::HarnessConnector(c) => Some(c.entries.iter().map(|e| e.name.clone()).collect()),
            _ => None,
        }).ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?;
        project.harness_types.push(sch::HarnessType { name: asked.to_string(), signals: entries.clone() });
        (asked.to_string(), entries)
    };
    let sh = project.sheets.get_mut(sheet).ok_or_else(|| Error::Refused(format!("no sheet {sheet}")))?;
    let item = sh.items.iter_mut().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?;
    let sch::Kind::HarnessConnector(c) = &mut item.kind else { return Err(Error::Refused(format!("item {id} is not a harness connector"))) };
    if same(&c.type_name, &type_name) {
        // The same type again: the entries a person left out stay out.
        c.type_name = type_name;
        return Ok(());
    }
    let old_exit = coppercraft_connect::harness::exit_point(c);
    let old = std::mem::take(&mut c.entries);
    let mut entries: Vec<Option<sch::HarnessEntry>> = vec![None; signals.len()];
    let mut missing = vec![];
    for (i, sig) in signals.iter().enumerate() {
        match old.iter().find(|e| same(&e.name, sig)) {
            Some(e) => entries[i] = Some(e.clone()),
            None => missing.push(i),
        }
    }
    let off = |slot: i64| mil(PITCH * slot as f64);
    let mut used: Vec<i64> = entries.iter().flatten().map(|e| e.offset).collect();
    let mut slot = 1;
    for i in missing {
        while used.contains(&off(slot)) {
            slot += 1;
        }
        let offset = off(slot);
        used.push(offset);
        entries[i] = Some(sch::HarnessEntry { name: signals[i].clone(), offset });
        slot += 1;
    }
    c.entries = entries.into_iter().flatten().collect();
    c.type_name = type_name;
    let max = c.entries.iter().map(|e| e.offset).max().unwrap_or(0);
    let along_y = matches!(c.side, sch::Side::Left | sch::Side::Right);
    let limit = if along_y { c.size.y } else { c.size.x };
    if max > limit - mil(100.0) {
        if along_y { c.size.y = max + off(1) } else { c.size.x = max + off(1) }
    }
    let new_exit = coppercraft_connect::harness::exit_point(c);
    if new_exit != old_exit {
        // Growing moves the exit; a harness that ended on it follows.
        for i in &mut sh.items {
            if let sch::Kind::SignalHarness { points, .. } = &mut i.kind {
                follow_exit(points, old_exit, new_exit, along_y);
            }
        }
    }
    Ok(())
}

/// Take the end of a harness line from `from` to `to`, a connector's moved exit. A line that left
/// straight (`level` when the exit looks sideways) gets a step half way along, so no piece slants.
fn follow_exit(points: &mut Vec<coppercraft_model::geom::Point>, from: coppercraft_model::geom::Point, to: coppercraft_model::geom::Point, level: bool) {
    if points.len() < 2 {
        return;
    }
    for first in [true, false] {
        if !first {
            points.reverse();
        }
        if points[0] == from {
            points[0] = to;
            let next = points[1];
            if level && next.y == from.y && next.x != from.x {
                let x = from.x + (next.x - from.x) / 2;
                points.splice(1..1, [pt(x, to.y), pt(x, from.y)]);
            } else if !level && next.x == from.x && next.y != from.y {
                let y = from.y + (next.y - from.y) / 2;
                points.splice(1..1, [pt(to.x, y), pt(from.x, y)]);
            }
        }
        if !first {
            points.reverse();
        }
    }
}

/// What to say when an entry `added` is not a signal of its connector's harness type: the
/// signals of the type not on the connector, so the person can pick one.
pub(crate) fn entry_note(project: &coppercraft_model::Project, c: &sch::HarnessConnector, added: &str) -> Option<String> {
    let def = project.harness_types.iter().find(|t| t.name == c.type_name)?;
    if def.signals.iter().any(|s| same(s.as_str(), added)) {
        return None;
    }
    let unused: Vec<&str> = def.signals.iter().filter(|s| !c.entries.iter().any(|e| same(&e.name, s.as_str()))).map(String::as_str).collect();
    let rest = if unused.is_empty() {
        "every signal of the type is already on the connector".to_string()
    } else {
        format!("the type's unused signals are {}", unused.join(", "))
    };
    Some(format!("entry {added} is not a signal of harness type {}; {rest}", def.name))
}

#[cfg(test)]
mod tests {
    use coppercraft_model::sch;
    use serde_json::json;

    fn kinds(v: &serde_json::Value) -> Vec<String> {
        v["violations"].as_array().unwrap().iter().map(|x| x["kind"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn harness_commands_build_a_checked_harness() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.harness.type", json!({"name": "SPI", "signals": ["SCK", "MOSI"]})).unwrap();
        let a = s.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI"})).unwrap();
        assert_eq!(a["entries"], 2);
        let b = s.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["3000mil", "2000mil"], "type": "SPI", "side": "left"})).unwrap();
        // Connector a exits at (2000, 1700) mil, b at (3000, 1700) mil (height 600 mil).
        s.run("sch.place.signal_harness", json!({"sheet": 0, "points": [["2000mil", "1700mil"], ["3000mil", "1700mil"]]})).unwrap();
        let erc = s.run("sch.erc", json!({})).unwrap();
        // The harness itself is right; its four entries have no wire or label yet.
        let wrong = |k: &[String]| k.iter().any(|k| k.starts_with("harness") && k != "harness_unconnected_entry");
        assert!(!wrong(&kinds(&erc)), "{erc}");
        assert_eq!(kinds(&erc).iter().filter(|k| *k == "harness_unconnected_entry").count(), 4, "{erc}");
        // One extra entry has no partner; a wrong signal breaks the type.
        s.run("sch.place.harness_entry", json!({"sheet": 0, "id": a["id"], "name": "CS"})).unwrap();
        let k = kinds(&s.run("sch.erc", json!({})).unwrap());
        assert!(k.contains(&"harness_entry_unmatched".to_string()) && k.contains(&"harness_type_mismatch".to_string()), "{k:?}");
        assert!(s.run("sch.place.harness_entry", json!({"sheet": 0, "id": a["id"], "name": "CS"})).is_err(), "duplicate entry refused");
        s.run("sch.place.harness_entry", json!({"sheet": 0, "id": b["id"], "name": "CS"})).unwrap();
        s.run("sch.harness.type", json!({"name": "SPI", "signals": ["SCK", "MOSI", "CS"]})).unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": b["id"], "name": "rename_entry", "value": ["CS", "SS"]})).unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": b["id"], "name": "rename_entry", "value": ["SS", "CS"]})).unwrap();
        let k = kinds(&s.run("sch.erc", json!({})).unwrap());
        assert!(!wrong(&k), "{k:?}");
        // A loose harness is dangling; an unknown type is refused with the fix.
        s.run("sch.place.signal_harness", json!({"sheet": 0, "points": [["500mil", "500mil"], ["900mil", "500mil"]]})).unwrap();
        assert!(kinds(&s.run("sch.erc", json!({})).unwrap()).contains(&"harness_dangling".to_string()));
        let e = s.run("sch.place.harness_connector", json!({"sheet": 0, "at": [0, 0], "type": "NOPE"})).unwrap_err().to_string();
        assert!(e.contains("sch.harness.type"), "{e}");
    }

    #[test]
    fn an_entry_cannot_take_another_entrys_name_in_other_capitals() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.harness.type", json!({"name": "SPI"})).unwrap();
        let id = s.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI"})).unwrap()["id"].as_u64().unwrap();
        let e = s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "rename_entry", "value": ["MOSI", "sck"]})).unwrap_err().to_string();
        assert!(e.contains("already has an entry SCK"), "{e}");
        // An entry can still change its own capitals.
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "rename_entry", "value": ["SCK", "sck"]})).unwrap();
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "rename_entry", "value": ["sck", "SCK"]})).unwrap();
        // Two entries trade names and stay where they are.
        let names = |s: &crate::Session| s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            sch::Kind::HarnessConnector(c) => Some(c.entries.iter().map(|e| (e.name.clone(), e.offset)).collect::<Vec<_>>()),
            _ => None,
        }).unwrap();
        let before = names(&s);
        let (one, other) = (before[0].0.clone(), before[1].0.clone());
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "swap_entries", "value": [one, other]})).unwrap();
        let after = names(&s);
        assert_eq!((&after[0].0, &after[1].0), (&before[1].0, &before[0].0));
        assert!(after.iter().zip(&before).all(|(a, b)| a.1 == b.1) && after[2..] == before[2..]);
        assert!(s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "swap_entries", "value": ["SCK", "NOPE"]})).is_err());
        assert_eq!(names(&s), after);
    }
}
