//! The Navigator panel's data: the document hierarchy, every component with its pins and nets, and the
//! nets with their pins.

use coppercraft_engine_core::{Command, Error};
use coppercraft_model::sch;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

pub fn all() -> Vec<&'static Command> {
    vec![&PROJECT_NAVIGATOR, &SCH_NAVIGATOR_NET]
}

/// (sheet, nesting depth, path) in hierarchy order: the sheets no symbol points at are the roots,
/// each followed by the sheets its symbols stand for. A sheet used twice appears twice.
fn walk(p: &coppercraft_model::Project) -> Vec<(usize, usize, String, Option<u64>)> {
    let mut child_of: Vec<Vec<(u64, usize)>> = vec![vec![]; p.sheets.len()];
    let mut referenced = vec![false; p.sheets.len()];
    for (si, sheet) in p.sheets.iter().enumerate() {
        for item in &sheet.items {
            if let sch::Kind::SheetSymbol(ss) = &item.kind
                && let Some(c) = coppercraft_connect::child_sheet(p, ss)
                && c != si
            {
                child_of[si].push((item.id.0, c));
                referenced[c] = true;
            }
        }
    }
    fn go(p: &coppercraft_model::Project, child_of: &[Vec<(u64, usize)>], si: usize, depth: usize, path: &str, symbol: Option<u64>, stack: &mut Vec<usize>, out: &mut Vec<(usize, usize, String, Option<u64>)>) {
        let path = if path.is_empty() { p.sheets[si].name.clone() } else { format!("{path}/{}", p.sheets[si].name) };
        out.push((si, depth, path.clone(), symbol));
        if stack.contains(&si) {
            return;
        }
        stack.push(si);
        for &(id, c) in &child_of[si] {
            go(p, child_of, c, depth + 1, &path, Some(id), stack, out);
        }
        stack.pop();
    }
    let mut out = vec![];
    for si in 0..p.sheets.len() {
        if !referenced[si] {
            go(p, &child_of, si, 0, "", None, &mut vec![], &mut out);
        }
    }
    // Sheets only reachable through a cycle still get listed.
    for si in 0..p.sheets.len() {
        if !out.iter().any(|o| o.0 == si) {
            go(p, &child_of, si, 0, "", None, &mut vec![], &mut out);
        }
    }
    out
}

cmd!(PROJECT_NAVIGATOR, "project.navigator", "Navigator", "What the Navigator panel lists after a compile. `view` is hierarchy (default, Full Design Hierarchy: documents nested under the sheet symbols that use them), flattened (Flattened Hierarchy: one entry per sheet instance, with its path) or sheets (Individual Sheets: every sheet once). Returns `documents` (sheet, name, depth, path, symbol), `components` for the whole project (sheet, id, designator, comment, pins with number, name and net) and `nets` (name, pins, ports, items to select). `sheet` limits components and nets to one sheet.", edits: false, effect: Reads,
    example: json!({"view": "hierarchy"}),
    run: |s, v| {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct A { view: String, sheet: Option<usize> }
        let a: A = serde_json::from_value(v).map_err(|e| Error::Refused(format!("project.navigator: {e}")))?;
        let p = &s.project;
        if let Some(i) = a.sheet.filter(|&i| i >= p.sheets.len()) {
            return Err(Error::Refused(format!("no sheet {i} (the project has {} sheets)", p.sheets.len())));
        }
        // Each channel of a repeated sheet is there with its own parts, on the one drawn sheet.
        let design = coppercraft_connect::channels::parts(p);
        let drawn = |si: usize| design.instances.get(si).map_or(si, |i| i.sheet);
        let documents: Vec<Value> = match a.view.as_str() {
            "" | "hierarchy" => walk(&design.project).into_iter().map(|(si, depth, path, symbol)| json!({"sheet": drawn(si), "name": design.project.sheets[si].name, "depth": depth, "path": path, "symbol": symbol})).collect(),
            "flattened" => walk(&design.project).into_iter().map(|(si, _, path, symbol)| json!({"sheet": drawn(si), "name": design.project.sheets[si].name, "depth": 0, "path": path, "symbol": symbol})).collect(),
            "sheets" => p.sheets.iter().enumerate().map(|(si, sh)| json!({"sheet": si, "name": sh.name, "depth": 0, "path": sh.name, "symbol": null})).collect(),
            other => return Err(Error::Refused(format!("no view `{other}` (hierarchy, flattened or sheets)"))),
        };
        let nl = coppercraft_connect::netlist(p);
        let mut net_of: HashMap<(&str, &str), &str> = HashMap::new();
        for n in &nl.nets {
            for pr in &n.pins {
                net_of.insert((pr.designator.as_str(), pr.pin.as_str()), n.name.as_str());
            }
        }
        let mut components = vec![];
        for (si, sheet) in design.instances.iter().map(|i| i.sheet).zip(&design.project.sheets).filter(|(si, _)| a.sheet.is_none_or(|x| x == *si)) {
            for item in &sheet.items {
                let sch::Kind::Component(c) = &item.kind else { continue };
                let pins: Vec<Value> = c.symbol.pins.iter().filter(|pin| pin.part == 0 || pin.part == c.part).map(|pin| json!({"number": pin.number, "name": pin.name, "net": net_of.get(&(c.designator.as_str(), pin.number.as_str()))})).collect();
                components.push(json!({"sheet": si, "id": item.id.0, "designator": sch::part_designator(c), "comment": coppercraft_model::param(&c.params, "Value").unwrap_or(&c.lib_ref), "pins": pins}));
            }
        }
        components.sort_by(|x, y| coppercraft_model::designator_key(x["designator"].as_str().unwrap_or("")).cmp(&coppercraft_model::designator_key(y["designator"].as_str().unwrap_or(""))));
        // Ports and power ports that name a net, by net name.
        let mut ports: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for ((si, id), net) in &nl.items {
            let si = drawn(*si);
            if let Some(it) = p.sheets.get(si).and_then(|sh| sh.items.iter().find(|i| i.id == *id))
                && let sch::Kind::Port(port) = &it.kind
            {
                ports.entry(net.as_str()).or_default().push(json!({"sheet": si, "id": id.0, "name": port.name}));
            }
        }
        let mut on_net: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for ((si, id), net) in &nl.items {
            on_net.entry(net.as_str()).or_default().push(json!({"sheet": drawn(*si), "id": id.0}));
        }
        // A net shared by several channels passes the same drawn object in each.
        for list in ports.values_mut().chain(on_net.values_mut()).filter(|_| design.repeated()) {
            let mut seen = std::collections::HashSet::new();
            list.retain(|v| seen.insert((v["sheet"].as_u64(), v["id"].as_u64())));
        }
        let nets: Vec<Value> = nl.nets.iter().filter(|n| a.sheet.is_none_or(|x| n.pins.iter().any(|pr| design.uses(x).any(|k| design.project.sheets[k].items.iter().any(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == pr.designator)))))).map(|n| json!({"name": n.name, "pins": n.pins.iter().map(|pr| format!("{}.{}", pr.designator, pr.pin)).collect::<Vec<_>>(), "ports": ports.get(n.name.as_str()).cloned().unwrap_or_default(), "items": on_net.get(n.name.as_str()).cloned().unwrap_or_default()})).collect();
        Ok(json!({"view": if a.view.is_empty() { "hierarchy" } else { &a.view }, "documents": documents, "components": components, "nets": nets}))
    });

cmd!(SCH_NAVIGATOR_NET, "sch.navigator.net", "Interactive Navigation", "The net an object is on, as Interactive Navigation shows it after a click: `sheet` and `id` of a wire, net label, power port or port give the net `name`, its `pins` (designator.pin) and the `items` on every sheet that belong to it (to highlight or select).", edits: false, effect: Reads,
    example: json!({"sheet": 0, "id": 1}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64 }
        let a: A = serde_json::from_value(v).map_err(|e| Error::Refused(format!("sch.navigator.net: {e}")))?;
        let nl = coppercraft_connect::netlist(&s.project);
        let key = (a.sheet, coppercraft_model::Id(a.id));
        let Some(name) = nl.items.get(&key) else {
            return Err(Error::Refused(format!("item {} on sheet {} is not on a net that has pins (click a wire, label, port or power port that is connected to a part)", a.id, a.sheet)));
        };
        let pins: Vec<String> = nl.get(name).map(|n| n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect()).unwrap_or_default();
        let on: std::collections::BTreeSet<(usize, u64)> = nl.items.iter().filter(|(_, n)| *n == name).map(|((si, id), _)| (nl.drawn.get(*si).copied().unwrap_or(*si), id.0)).collect();
        let items: Vec<Value> = on.into_iter().map(|(si, id)| json!({"sheet": si, "id": id})).collect();
        Ok(json!({"name": name, "pins": pins, "items": items}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn navigator_lists_every_component_and_nests_child_sheets() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        let sym = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Sub", "file": "Sub.SchDoc", "entries": []})).unwrap();
        s.run("sch.design.create_sheet_from_symbol", json!({"sheet": 0, "id": sym["id"]})).unwrap();
        for (sheet, d) in [(0, "R1"), (1, "R2"), (1, "R3")] {
            s.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["2000mil", format!("{}mil", 1000 + 500 * d.len() as i64 * (d.as_bytes()[1] - b'0') as i64)], "designator": d})).unwrap();
        }
        let n = s.run("project.navigator", json!({})).unwrap();
        let docs = n["documents"].as_array().unwrap();
        assert_eq!((docs[0]["name"].as_str(), docs[0]["depth"].as_u64()), (Some("Top"), Some(0)));
        assert_eq!((docs[1]["name"].as_str(), docs[1]["depth"].as_u64()), (Some("Sub"), Some(1)));
        // Components cover every sheet and match project.summary.
        let summary: u64 = s.run("project.summary", json!({})).unwrap()["sheets"].as_array().unwrap().iter().map(|x| x["components"].as_u64().unwrap()).sum();
        assert_eq!(n["components"].as_array().unwrap().len() as u64, summary);
        assert_eq!(summary, 3);
        assert_eq!(n["components"][0]["pins"].as_array().unwrap().len(), 2);
        let flat = s.run("project.navigator", json!({"view": "flattened"})).unwrap();
        assert_eq!(flat["documents"][1]["path"], "Top/Sub");
        assert_eq!(flat["documents"][1]["depth"], 0);
        assert!(s.run("project.navigator", json!({"view": "sideways"})).unwrap_err().to_string().contains("hierarchy, flattened or sheets"));
    }

    #[test]
    fn interactive_navigation_gives_the_net_and_pins_of_a_clicked_wire() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1"})).unwrap();
        let pins = s.run("inspect.pins", json!({"designator": "R1"})).unwrap();
        let p = pins["pins"].as_array().unwrap().iter().find(|p| p["pin"] == "1").unwrap()["at"].clone();
        let (x, y) = (p["x"].as_i64().unwrap(), p["y"].as_i64().unwrap());
        let w = s.run("sch.place.wire", json!({"sheet": 0, "points": [[x, y], [x - 25400 * 500, y]]})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [x - 25400 * 200, y], "text": "SIG"})).unwrap();
        let n = s.run("sch.navigator.net", json!({"sheet": 0, "id": w["id"]})).unwrap();
        assert_eq!(n["name"], "SIG");
        assert_eq!(n["pins"], json!(["R1.1"]));
        assert!(n["items"].as_array().unwrap().len() >= 2, "the wire and the label");
        let nav = s.run("project.navigator", json!({})).unwrap();
        assert!(nav["nets"].as_array().unwrap().iter().any(|x| x["name"] == "SIG" && !x["items"].as_array().unwrap().is_empty()));
        assert!(s.run("sch.navigator.net", json!({"sheet": 0, "id": 999_999})).is_err());
    }
}
