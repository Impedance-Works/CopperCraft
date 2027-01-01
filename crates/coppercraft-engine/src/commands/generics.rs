//! Generic parts: the kinds of part in `generics.txt` and the library parts they place.

use crate::{Command, params};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&LIB_GENERICS]
}

cmd!(LIB_GENERICS, "library.generics", "Generic Parts", "List generic parts: kinds of part such as a resistor or an NPN transistor, with the library part that each package and pinout places. `query` finds them by words in the name, kind, search words, package or part id, `package` narrows the packages listed, and a package with more than one pinout needs the pinout from the datasheet of the part you will buy; with neither param each entry leaves out `packages` and gives only `package_count`.", edits: false, effect: Reads,
    example: json!({"query": "npn"}),
    run: |_, v| {
        #[derive(Deserialize)]
        struct A {
            #[serde(default)]
            query: String,
            #[serde(default)]
            package: String,
        }
        let a: A = params("library.generics", v)?;
        let narrow = a.package.trim().to_lowercase();
        let has_filter = !a.query.trim().is_empty() || !narrow.is_empty();
        let mut out = vec![];
        for g in coppercraft_parts::generics::search(&a.query) {
            let mut packages: Vec<(&str, Vec<&coppercraft_parts::generics::Choice>)> = vec![];
            for c in &g.choices {
                if !narrow.is_empty() && !c.package.to_lowercase().contains(&narrow) {
                    continue;
                }
                match packages.iter_mut().find(|(p, _)| *p == c.package.as_str()) {
                    Some((_, lines)) => lines.push(c),
                    None => packages.push((c.package.as_str(), vec![c])),
                }
            }
            if !narrow.is_empty() && packages.is_empty() {
                continue;
            }
            let mut o = json!({"name": g.name, "kind": g.kind, "pinout_later": g.later.is_some(), "package_count": packages.len()});
            if has_filter {
                o["packages"] = json!(packages.iter().map(|(package, lines)| json!({
                    "package": package,
                    "pinouts": lines.iter().map(|c| json!({"pinout": c.pinout, "part": c.part, "source": c.source})).collect::<Vec<_>>(),
                })).collect::<Vec<_>>());
            }
            out.push(o);
        }
        Ok(Value::Array(out))
    });

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    fn run(v: Value) -> Value {
        crate::session().run("library.generics", v).unwrap()
    }

    #[test]
    fn a_query_lists_the_generic_parts_with_their_packages_and_sources() {
        let r = run(json!({"query": "npn"}));
        let rows = r.as_array().unwrap();
        let npn = rows.iter().find(|g| g["name"] == "NPN transistor").unwrap_or_else(|| panic!("no NPN transistor in {r}"));
        assert_eq!(npn["kind"], "Transistors");
        let packages = npn["packages"].as_array().unwrap();
        let sot23 = packages.iter().find(|p| p["package"] == "SOT-23").unwrap_or_else(|| panic!("no SOT-23 in {}", npn));
        let pinouts = sot23["pinouts"].as_array().unwrap();
        assert!(pinouts.iter().any(|p| p["part"] == "SOT23-NPN" && p["pinout"] == "1 B, 2 E, 3 C" && p["source"].as_str().is_some_and(|s| s.contains("onsemi"))), "{pinouts:?}");
        assert!(pinouts.iter().any(|p| p["part"] == "SOT23-NPN-EBC" && p["pinout"] == "1 E, 2 B, 3 C"), "{pinouts:?}");
    }

    #[test]
    fn no_params_lists_every_generic_without_packages() {
        let r = run(json!({}));
        let rows = r.as_array().unwrap();
        assert_eq!(rows.len(), coppercraft_parts::generics::all().len());
        assert!(rows.iter().all(|g| g.get("packages").is_none() && g["package_count"].as_u64().is_some_and(|n| n > 0)), "{r}");
    }

    #[test]
    fn search_marks_parts_that_belong_to_a_generic() {
        let mut s = crate::session();
        let r = s.run("library.search", json!({"query": "0603 res", "limit": 50})).unwrap();
        let rows = r.as_array().unwrap();
        let row = rows.iter().find(|p| p["id"] == "RES-0603").unwrap_or_else(|| panic!("no RES-0603 in {r}"));
        assert_eq!(row["generic"], json!({"name": "Resistor", "package": "0603 (1608 metric)", "pinout": ""}));
        let r = s.run("library.search", json!({"query": "RP2040"})).unwrap();
        let rows = r.as_array().unwrap();
        let row = rows.iter().find(|p| p["id"] == "RP2040").unwrap_or_else(|| panic!("no RP2040 in {r}"));
        assert!(row.get("generic").is_none(), "{row}");
    }
}
