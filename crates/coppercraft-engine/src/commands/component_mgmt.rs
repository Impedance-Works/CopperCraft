//! Tools > Component Management and Generate Footprint Report: what every placed part is, where it
//! came from and whether it still matches its library. Neither changes the design.

use super::libsync::symbol_changes;
use crate::{no_params, Command, Error, Session, params};
use coppercraft_model::{pcb, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn all() -> Vec<&'static Command> {
    vec![&MANAGEMENT, &FOOTPRINT_REPORT]
}

/// Each part's places, as sheet, item id and component, by its two-part key.
type Places<'a> = BTreeMap<(&'a str, &'a str), Vec<(usize, u64, &'a sch::Component)>>;

/// The components by designator and library part, a part of several units once (its first unit speaks for it).
fn parts(s: &Session) -> Places<'_> {
    let mut out = Places::new();
    for (si, sheet) in s.project.sheets.iter().enumerate() {
        for item in &sheet.items {
            if let sch::Kind::Component(c) = &item.kind {
                // Parts not numbered yet share `R?`: the id keeps them apart below.
                out.entry((c.designator.as_str(), c.lib_ref.as_str())).or_default().push((si, item.id.0, c));
            }
        }
    }
    out
}

/// How a placed part stands against its library: `current`, `out of date` or `not in a library`.
fn state(s: &Session, units: &[(usize, u64, &sch::Component)]) -> &'static str {
    let Some(part) = s.library.get(&units[0].2.lib_ref) else { return "not in a library" };
    let same = units.iter().all(|(_, _, c)| symbol_changes(&c.symbol, &part.unit(c.part.max(1))).is_none() && c.part_count == part.unit_count());
    if same { "current" } else { "out of date" }
}

fn param(c: &sch::Component, names: &[&str]) -> String {
    names.iter().find_map(|n| c.params.iter().find(|p| p.name.eq_ignore_ascii_case(n) && !p.value.is_empty())).map_or(String::new(), |p| p.value.clone())
}

cmd!(MANAGEMENT, "sch.tools.component_management", "Component Management", "The table of every component on the schematic and where it stands: library part, the `library` it comes from, value, manufacturer part number, supplier number, footprint, whether the part was `verified` against its datasheet, and `state`: current, out of date (its symbol differs from the library's) or not in a library. `state` as a parameter keeps the rows in that state. Update the ones out of date with library.update_symbols.", edits: false, effect: Reads,
    example: json!({"state": "out of date"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { state: Option<String> }
        const STATES: [&str; 3] = ["current", "out of date", "not in a library"];
        let a: A = params("sch.tools.component_management", v)?;
        if let Some(w) = a.state.as_deref().filter(|w| !STATES.contains(w)) {
            return Err(Error::Refused(format!("no state `{w}`; `state` is one of: {}", STATES.join(", "))));
        }
        let mut rows: Vec<Value> = vec![];
        let mut counts: BTreeMap<&str, usize> = STATES.iter().map(|w| (*w, 0)).collect();
        for ((designator, _), units) in parts(s) {
            // Unnumbered parts are separate parts; the units of a numbered one are one part.
            let single = designator.ends_with('?');
            for part in units.chunks(if single { 1 } else { units.len() }) {
                let (sheet, id, c) = part[0];
                let now = state(s, part);
                *counts.entry(now).or_default() += 1;
                if a.state.as_deref().is_some_and(|w| w != now) { continue }
                let lib = s.library.get(&c.lib_ref);
                rows.push(json!({
                    "designator": designator, "sheet": sheet, "id": id, "part": c.lib_ref,
                    "library": lib.map(|p| s.part_source(&p.id)), "state": now,
                    "value": coppercraft_model::params::comment(c).unwrap_or_default(),
                    "mpn": param(c, &["MPN", "Manufacturer Part Number"]), "supplier": param(c, &["LCSC", "Supplier PN", "Supplier Part Number"]),
                    "footprint": c.footprints.first().cloned().or_else(|| lib.map(|p| p.footprint.name.clone())).unwrap_or_default(),
                    "verified": lib.is_some_and(|p| p.verified.is_some()),
                }));
            }
        }
        Ok(json!({"count": rows.len(), "current": counts["current"], "out_of_date": counts["out of date"], "not_in_library": counts["not in a library"], "rows": rows}))
    });

cmd!(FOOTPRINT_REPORT, "sch.tools.generate_footprint_report", "Generate Footprint Report", "Every footprint the schematic's components use, with how many parts have it, their designators, its pad count and whether a loaded library has it. `none` lists the components with no footprint, which cannot go on a board. Use it to see which footprints to check before a board is made; sch.tools.footprint_manager.set changes them.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("sch.tools.generate_footprint_report", v)?;
        let mut by: BTreeMap<String, (String, BTreeSet<&str>)> = BTreeMap::new();
        let mut none: BTreeSet<&str> = BTreeSet::new();
        for ((designator, _), units) in parts(s) {
            for (_, _, c) in units {
                let name = c.footprints.first().map(String::as_str).filter(|n| !n.is_empty()).or_else(|| s.library.get(&c.lib_ref).map(|p| p.footprint.name.as_str())).unwrap_or("");
                if name.is_empty() {
                    none.insert(designator);
                } else {
                    by.entry(name.to_lowercase()).or_insert_with(|| (name.to_string(), BTreeSet::new())).1.insert(designator);
                }
            }
        }
        let pads = |name: &str| s.library.parts.iter().chain(s.footprints.iter().map(|f| &f.part)).find(|p| p.footprint.name.eq_ignore_ascii_case(name)).map(|p| p.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count());
        let rows: Vec<Value> = by.into_values().map(|(name, used)| {
            let pads = pads(&name);
            json!({"footprint": name, "parts": used.len(), "pads": pads, "in_library": pads.is_some(), "designators": used})
        }).collect();
        Ok(json!({"count": rows.len(), "footprints": rows, "none": none}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    #[test]
    fn two_parts_with_one_designator_get_a_row_each() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "CAP-0603", "at": ["2000mil", "1000mil"], "designator": "R1"})).unwrap();
        let r = s.run("sch.tools.component_management", json!({})).unwrap();
        let rows = r["rows"].as_array().unwrap();
        let mut parts: Vec<&str> = rows.iter().map(|x| x["part"].as_str().unwrap()).collect();
        parts.sort();
        assert_eq!((rows.len(), parts), (2, vec!["CAP-0603", "RES-0603"]), "{r}");
        assert_eq!((&r["current"], &r["out_of_date"]), (&json!(2), &json!(0)), "{r}");
    }
}
