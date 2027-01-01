//! Parameter Manager data: the Parameter Table Editor's rows and columns for the chosen objects, and
//! Accept Changes as one change order.

use super::sheets::{canonical, set_param};
use super::Error;
use crate::{Command, Session};
use coppercraft_model::{Id, sch};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_PARAMS_TABLE, &SCH_PARAMS_APPLY, &SCH_PARAMS_SET_COLUMNS]
}

/// The project parameter that keeps the column order the user chose.
const ORDER_PARAM: &str = "ParameterManagerColumns";

fn saved_order(s: &Session) -> Vec<String> {
    coppercraft_model::param(&s.project.params, ORDER_PARAM).map(|v| v.split('|').filter(|x| !x.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(default)]
struct Include {
    parts: bool,
    ports: bool,
    sheet_symbols: bool,
}

impl Default for Include {
    fn default() -> Self {
        Self { parts: true, ports: false, sheet_symbols: false }
    }
}

cmd!(SCH_PARAMS_TABLE, "sch.parameters.table", "Parameter Table", "The Parameter Manager's table: one row per object, one column per parameter, empty where an object lacks the parameter. `include` picks the owners ({parts: true, ports: false, sheet_symbols: false}); `only` limits it to [{sheet, id}] objects (Selected Objects Only); `sheet` limits it to one sheet; `exclude_system` (default true) drops internal and LibReference parameters. Columns follow the order saved with sch.parameters.set_columns, then first appearance. A multi-unit part is one row. Ports and sheet symbols are listed read-only (`readonly`).", edits: false, effect: Reads,
    example: json!({"include": {"parts": true}}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(default)]
        struct A { include: Include, only: Option<Vec<Value>>, sheet: Option<usize>, exclude_system: bool }
        impl Default for A {
            fn default() -> Self {
                Self { include: Include::default(), only: None, sheet: None, exclude_system: true }
            }
        }
        let a: A = super::params("sch.parameters.table", v)?;
        if let Some(i) = a.sheet.filter(|&i| i >= s.project.sheets.len()) {
            return Err(Error::Refused(format!("no sheet {i} (the project has {} sheets)", s.project.sheets.len())));
        }
        let only: Option<Vec<(usize, u64)>> = match &a.only {
            None => None,
            Some(entries) => {
                let mut parsed = Vec::with_capacity(entries.len());
                for entry in entries {
                    let need = |k: &str| entry.get(k).and_then(Value::as_u64).ok_or_else(|| {
                        Error::Refused(format!("`only` entry {entry} needs a numeric `{k}`: give each entry {{\"sheet\": <number>, \"id\": <number>}}"))
                    });
                    parsed.push((need("sheet")? as usize, need("id")?));
                }
                Some(parsed)
            }
        };
        let mut columns: Vec<String> = vec![];
        let mut rows: Vec<Value> = vec![];
        let mut seen_units: std::collections::HashSet<String> = std::collections::HashSet::new();
        let add = |columns: &mut Vec<String>, name: &str| {
            if !columns.iter().any(|c| c.eq_ignore_ascii_case(name)) {
                columns.push(name.to_string());
            }
        };
        for (si, sheet) in s.project.sheets.iter().enumerate().filter(|(si, _)| a.sheet.is_none_or(|x| x == *si)) {
            for item in &sheet.items {
                if only.as_ref().is_some_and(|o| !o.contains(&(si, item.id.0))) {
                    continue;
                }
                match &item.kind {
                    sch::Kind::Component(c) if a.include.parts => {
                        // A later unit of an annotated multi-unit part is already a row.
                        let unit = c.part_count > 1 && !c.designator.ends_with('?');
                        if unit && !seen_units.insert(c.designator.clone()) {
                            continue;
                        }
                        let mut values = serde_json::Map::new();
                        for p in c.params.iter().filter(|p| !(a.exclude_system && (p.name.starts_with('_') || p.name.eq_ignore_ascii_case("LibReference")))) {
                            add(&mut columns, &p.name);
                            values.insert(p.name.clone(), json!(p.value));
                        }
                        rows.push(json!({"sheet": si, "id": item.id.0, "kind": "part", "designator": c.designator, "unit": unit, "readonly": false, "values": values}));
                    }
                    sch::Kind::Port(p) if a.include.ports => {
                        add(&mut columns, "Name");
                        rows.push(json!({"sheet": si, "id": item.id.0, "kind": "port", "designator": p.name, "unit": false, "readonly": true, "values": {"Name": p.name}}));
                    }
                    sch::Kind::SheetSymbol(ss) if a.include.sheet_symbols => {
                        add(&mut columns, "Name");
                        add(&mut columns, "File Name");
                        rows.push(json!({"sheet": si, "id": item.id.0, "kind": "sheet_symbol", "designator": ss.name, "unit": false, "readonly": true, "values": {"Name": ss.name, "File Name": ss.file}}));
                    }
                    _ => {}
                }
            }
        }
        let order = saved_order(s);
        let pos = |c: &String| order.iter().position(|o| o.eq_ignore_ascii_case(c)).unwrap_or(usize::MAX);
        columns.sort_by_key(pos); // stable: unsaved columns keep their first-appearance order
        Ok(json!({"columns": columns, "rows": rows}))
    });

cmd!(SCH_PARAMS_SET_COLUMNS, "sch.parameters.set_columns", "Parameter Column Order", "Save the Parameter Manager's column order (`columns`, parameter names) with the project. Columns not named follow in their first-appearance order.", edits: true,
    example: json!({"columns": ["Value", "MPN"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { columns: Vec<String> }
        let a: A = super::params("sch.parameters.set_columns", v)?;
        if let Some(bad) = a.columns.iter().find(|c| c.contains('|') || c.trim().is_empty()) {
            return Err(Error::Refused(format!("`{bad}` cannot be a column name: it is empty or contains `|`")));
        }
        if let Some((_, dup)) = a.columns.iter().enumerate().find(|(i, c)| a.columns[..*i].iter().any(|o| o.eq_ignore_ascii_case(c))) {
            return Err(Error::Refused(format!("`{dup}` is listed twice in `columns`: list each column once")));
        }
        set_param(&mut s.project.params, ORDER_PARAM, a.columns.join("|"));
        Ok(json!({"columns": a.columns}))
    });

cmd!(SCH_PARAMS_APPLY, "sch.parameters.apply", "Accept Parameter Changes", "Parameter Manager > Accept Changes: apply `changes` ([{sheet, id, name, value}], or `designator` instead of sheet and id) in one undo step. A parameter an object lacks is created; `name` Designator renames every unit. Returns the change order (`changes`: designator, name, from, to) and skips cells that already hold the value. With `preview: true` it only returns the change order.", edits: true,
    example: json!({"changes": [{"designator": "R1", "name": "MPN", "value": "RC0603FR-0710KL"}], "preview": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct Change { #[serde(default)] sheet: usize, id: Option<u64>, designator: Option<String>, name: String, value: String }
        #[derive(Deserialize)]
        struct A { changes: Vec<Change>, #[serde(default)] preview: bool }
        let a: A = super::params("sch.parameters.apply", v)?;
        let mut order = vec![];
        // Work on a copy so a refused change leaves nothing half applied, and a preview leaves nothing.
        let mut draft = crate::session();
        draft.project = s.project.clone();
        for (n, ch) in a.changes.iter().enumerate() {
            let (sheet, id) = match (ch.id, &ch.designator) {
                (Some(id), _) => (ch.sheet, id),
                (None, Some(d)) => draft.project.sheets.iter().enumerate().find_map(|(si, sh)| sh.items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == *d)).map(|i| (si, i.id.0))).ok_or_else(|| Error::Refused(format!("no component {d} on any sheet")))?,
                (None, None) => return Err(Error::Refused("say which component: `designator` or `sheet` and `id`".into())),
            };
            let item = draft.project.sheets.get(sheet).and_then(|sh| sh.items.iter().find(|i| i.id == Id(id))).ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?;
            let sch::Kind::Component(c) = &item.kind else { return Err(Error::Refused(format!("item {id} on sheet {sheet} is not a part (ports and sheet symbols are read-only here)"))) };
            let name = canonical(ch.name.trim());
            if name.is_empty() && !c.params.iter().any(|p| p.name.trim().is_empty()) {
                return Err(Error::Refused(format!("change {}: the parameter needs a `name`, such as Value or MPN", n + 1)));
            }
            let from = if name.eq_ignore_ascii_case("Designator") { c.designator.clone() } else { coppercraft_model::param(&c.params, &name).unwrap_or("").to_string() };
            if from == ch.value {
                continue;
            }
            order.push(json!({"designator": c.designator, "sheet": sheet, "id": id, "name": name, "from": from, "to": ch.value}));
            super::set_sch_param(&mut draft, sheet, id, &name, &ch.value)?;
        }
        if !a.preview && !order.is_empty() {
            s.project = draft.project;
        }
        Ok(json!({"changes": order, "applied": !a.preview && !order.is_empty()}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    fn parts(n: usize) -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "B"})).unwrap();
        for i in 0..n {
            s.run("sch.place.part", json!({"sheet": i % 2, "part": "RES-0603", "at": [format!("{}mil", 1000 + 500 * i), "1000mil"], "designator": format!("R{}", i + 1)})).unwrap();
        }
        s.run("sch.set_param", json!({"designator": "R1", "name": "Zeta", "value": "X1"})).unwrap();
        s
    }

    #[test]
    fn the_table_lists_every_part_and_matches_the_summary() {
        let mut s = parts(5);
        let t = s.run("sch.parameters.table", json!({})).unwrap();
        let summary: u64 = s.run("project.summary", json!({})).unwrap()["sheets"].as_array().unwrap().iter().map(|x| x["components"].as_u64().unwrap()).sum();
        assert_eq!(t["rows"].as_array().unwrap().len() as u64, summary);
        assert_eq!(summary, 5);
        // A part without the parameter has no value (an empty cell), and the column exists.
        assert!(t["columns"].as_array().unwrap().iter().any(|c| c == "Zeta"));
        let r2 = t["rows"].as_array().unwrap().iter().find(|r| r["designator"] == "R2").unwrap();
        assert!(r2["values"].get("Zeta").is_none());
        let one = s.run("sch.parameters.table", json!({"sheet": 1})).unwrap();
        assert_eq!(one["rows"].as_array().unwrap().len(), 2);
        let some = s.run("sch.parameters.table", json!({"only": [{"sheet": 0, "id": t["rows"][0]["id"]}]})).unwrap();
        assert_eq!(some["rows"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_malformed_only_entry_is_refused() {
        let mut s = parts(3);
        let t = s.run("sch.parameters.table", json!({})).unwrap();
        let first = t["rows"][0].clone();
        let ok = s.run("sch.parameters.table", json!({"only": [{"sheet": first["sheet"], "id": first["id"]}]})).unwrap();
        assert_eq!(ok["rows"].as_array().unwrap().len(), 1);
        assert_eq!(ok["rows"][0]["id"], first["id"]);
        assert_eq!(s.run("sch.parameters.table", json!({"only": []})).unwrap()["rows"].as_array().unwrap().len(), 0);
        for bad in [json!({"sheet": 0, "id": "3"}), json!({"sheet": 0}), json!("bad"), json!({"sheet": -1, "id": 3})] {
            let e = s.run("sch.parameters.table", json!({"only": [bad]})).unwrap_err().to_string();
            assert!(e.contains("only") && e.contains("entry"), "{e}");
        }
    }

    #[test]
    fn accept_changes_is_one_undo_step_and_an_empty_cell_creates_the_parameter() {
        let mut s = parts(3);
        let undo = s.undo.len();
        let changes = json!([{"designator": "R2", "name": "Zeta", "value": "Y2"}, {"designator": "R3", "name": "Zeta", "value": "Y3"}, {"designator": "R1", "name": "Zeta", "value": "X1"}, {"designator": "R1", "name": "Designator", "value": "R9"}]);
        let p = s.run("sch.parameters.apply", json!({"changes": changes, "preview": true})).unwrap();
        assert_eq!(p["changes"].as_array().unwrap().len(), 3, "R1's unchanged Zeta is skipped");
        assert_eq!(p["changes"][0]["from"], "");
        assert!(s.project.sch_components().all(|(_, c)| coppercraft_model::param(&c.params, "Zeta") != Some("Y2")), "a preview changes nothing");
        s.run("sch.parameters.apply", json!({"changes": changes})).unwrap();
        assert_eq!(s.undo.len(), undo + 1);
        fn mpn(s: &Session, d: &str) -> Option<String> {
            s.project.sch_components().find(|(_, c)| c.designator == d).map(|(_, c)| coppercraft_model::param(&c.params, "Zeta").unwrap_or("").to_string())
        }
        assert_eq!((mpn(&s, "R2").as_deref(), mpn(&s, "R3").as_deref(), mpn(&s, "R9").as_deref()), (Some("Y2"), Some("Y3"), Some("X1")));
        s.undo();
        assert_eq!(mpn(&s, "R1").as_deref(), Some("X1"));
        assert!(mpn(&s, "R2").as_deref() == Some(""));
        // A bad row refuses the whole order.
        let e = s.run("sch.parameters.apply", json!({"changes": [{"designator": "R2", "name": "Zeta", "value": "Z"}, {"designator": "R77", "name": "Zeta", "value": "Z"}]})).unwrap_err();
        assert!(e.to_string().contains("R77"));
        assert_eq!(mpn(&s, "R2").as_deref(), Some(""));
    }

    #[test]
    fn column_order_is_saved_with_the_project() {
        let mut s = parts(2);
        s.run("sch.set_param", json!({"designator": "R2", "name": "Alpha", "value": "1"})).unwrap();
        s.run("sch.parameters.set_columns", json!({"columns": ["Alpha", "Zeta"]})).unwrap();
        let cols = s.run("sch.parameters.table", json!({})).unwrap()["columns"].clone();
        let names: Vec<&str> = cols.as_array().unwrap().iter().filter_map(|c| c.as_str()).collect();
        assert_eq!(&names[..2], ["Alpha", "Zeta"]);
        assert!(s.run("sch.parameters.set_columns", json!({"columns": ["a|b"]})).is_err());
    }
    #[test]
    fn the_table_refuses_a_malformed_only_list() {
        let mut s = parts(2);
        for only in [json!([{"sheet": 0}]), json!([{"sheet": -1, "id": 0}]), json!(["x"]), json!([{"sheet": 0, "id": "1"}])] {
            let e = s.run("sch.parameters.table", json!({"only": only})).unwrap_err().to_string();
            assert!(e.contains("sheet") && e.contains("id"), "{only}: {e}");
        }
    }

    #[test]
    fn an_empty_parameter_name_is_refused() {
        let mut s = parts(2);
        let before = s.project.clone();
        for name in [" ", ""] {
            let e = s.run("sch.parameters.apply", json!({"changes": [{"designator": "R1", "name": name, "value": "1"}]})).unwrap_err().to_string();
            assert!(e.contains("name"), "{name:?}: {e}");
            assert_eq!(s.project, before);
        }
    }

    #[test]
    fn a_column_cannot_be_listed_twice() {
        let mut s = parts(2);
        let before = s.project.clone();
        let e = s.run("sch.parameters.set_columns", json!({"columns": ["Value", "value"]})).unwrap_err().to_string();
        assert!(e.contains("twice"), "{e}");
        assert_eq!(s.project, before);
    }

}
