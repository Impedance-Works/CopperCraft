//! Show or hide one parameter's text on many schematic parts in one step, as editing the
//! Parameter Manager or the Properties panel would do part by part.

use super::comp_params::{owned, set_visible};
use crate::{Command, Error, Sel, params};
use coppercraft_model::sch;
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_PARAMS_SHOW]
}

cmd!(SCH_PARAMS_SHOW, "sch.parameters.show", "Show Or Hide Part Text", "Show or hide one kind of text on many schematic parts at once, such as every part's Tolerance or its Comment. `name` is the parameter whose text to change (Designator and Comment are the built-in texts of every part); `visible` true draws its text on the sheet and false removes it from the drawing while the parameter stays on the part. Choose the parts with `designators` (a list of designators), `sheet` (a sheet number) or `selection: true` (the parts selected now), or leave all three out for every part in the project; give only one of them. Parts that do not have the parameter are skipped and counted. Returns how many parts changed, were already as asked, or lacked it, and the sheet and id of each part changed. One undo step takes it all back.", edits: true,
    example: json!({"name": "Designator", "visible": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, visible: bool, designators: Option<Vec<String>>, sheet: Option<usize>, #[serde(default)] selection: bool }
        let a: A = params("sch.parameters.show", v)?;
        let name = a.name.trim().to_string();
        if name.is_empty() {
            return Err(Error::Refused("the parameter needs a `name` (e.g. Tolerance, Designator or Comment)".into()));
        }
        if name.starts_with('_') {
            return Err(Error::Refused(format!("`{name}` is an internal name (names starting with _ are kept for CopperCraft)")));
        }
        let built_in = coppercraft_model::params::BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(&name));
        let name = coppercraft_model::params::BUILT_IN.iter().find(|b| b.eq_ignore_ascii_case(&name)).map_or(name, |b| b.to_string());
        let choices = usize::from(a.designators.is_some()) + usize::from(a.sheet.is_some()) + usize::from(a.selection);
        if choices > 1 {
            return Err(Error::Refused("give only one of `designators`, `sheet` or `selection` (or none for every part in the project)".into()));
        }
        if let Some(i) = a.sheet.filter(|&i| i >= s.project.sheets.len()) {
            return Err(Error::Refused(format!("no sheet {i} (the project has {} sheets)", s.project.sheets.len())));
        }
        super::comp_params::check_designators(s, a.designators.as_deref())?;
        let selected: Vec<(usize, u64)> = if a.selection {
            s.selection.iter().filter_map(|x| if let Sel::Sheet { sheet, id } = x { Some((*sheet, *id)) } else { None }).collect()
        } else {
            vec![]
        };
        let (mut changed, mut already, mut without, mut matched) = (0usize, 0usize, 0usize, 0usize);
        let (mut ids, mut names) = (vec![], Vec::<String>::new());
        for (si, sheet) in s.project.sheets.iter_mut().enumerate() {
            if a.sheet.is_some_and(|x| x != si) {
                continue;
            }
            sheet.items.iter_mut().for_each(|i| {
                owned(i);
            });
            let room = sch::LabelRoom::new(sheet);
            for it in &mut sheet.items {
                let id = it.id.0;
                let sch::Kind::Component(c) = &mut it.kind else { continue };
                if let Some(ds) = &a.designators && !ds.iter().any(|d| d.eq_ignore_ascii_case(&c.designator)) {
                    continue;
                }
                if a.selection && !selected.contains(&(si, id)) {
                    continue;
                }
                matched += 1;
                for p in &c.params {
                    if !p.name.starts_with('_') && names.len() < 10 && !names.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) {
                        names.push(p.name.clone());
                    }
                }
                let part_name = if built_in { Some(name.clone()) } else { c.params.iter().find(|p| p.name.eq_ignore_ascii_case(&name)).map(|p| p.name.clone()) };
                let Some(part_name) = part_name else {
                    without += 1;
                    continue;
                };
                let is_shown = match &c.shown {
                    Some(l) => l.iter().any(|t| t.name.eq_ignore_ascii_case(&part_name)),
                    None => part_name == "Designator" || part_name == "Comment",
                };
                if is_shown == a.visible {
                    already += 1;
                    continue;
                }
                let drawn = room.labels(c);
                set_visible(&room, c, drawn, &part_name, a.visible);
                changed += 1;
                ids.push(json!({"sheet": si, "id": id}));
            }
        }
        if changed + already == 0 {
            if matched == 0 {
                let ask = if let Some(ds) = &a.designators {
                    if ds.is_empty() {
                        "no designators were given: give at least one, or leave `designators` out for every part".to_string()
                    } else {
                        format!("no part matches the designators {}: check them, or leave `designators` out for every part", ds.iter().map(|d| format!("`{d}`")).collect::<Vec<_>>().join(", "))
                    }
                } else if a.selection {
                    "no selected part matches: select one or more parts on the schematic, or use `designators` or `sheet`".to_string()
                } else if let Some(i) = a.sheet {
                    format!("no part on sheet {i} matches: choose another sheet, or leave `sheet` out for every part")
                } else {
                    "no part matches: the project has no parts (place one with sch.place.part)".to_string()
                };
                return Err(Error::Refused(ask));
            }
            let list = if names.is_empty() { "none".to_string() } else { names.join(", ") };
            return Err(Error::Refused(format!("no part has `{name}`; the parts have {list}")));
        }
        Ok(json!({"changed": changed, "already": already, "without": without, "ids": ids}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    fn three_parts() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (d, x) in [("R1", "1000mil"), ("R2", "2000mil"), ("R3", "3000mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": d})).unwrap();
        }
        for d in ["R1", "R2"] {
            s.run("sch.component.set_param", json!({"designator": d, "name": "Tolerance", "value": "1%", "visible": true})).unwrap();
        }
        s
    }

    fn has_text(s: &Session, d: &str) -> bool {
        let (_, c) = s.project.sch_components().find(|(_, c)| c.designator == d).unwrap();
        coppercraft_model::params::component_params(c).iter().any(|(n, _)| n.eq_ignore_ascii_case("Tolerance"))
    }

    #[test]
    fn hides_and_shows_parameter_text_on_many_parts() {
        let mut s = three_parts();
        assert!(has_text(&s, "R1") && has_text(&s, "R2") && !has_text(&s, "R3"));
        let r = s.run("sch.parameters.show", json!({"name": "tolerance", "visible": false})).unwrap();
        assert_eq!((r["changed"].as_u64(), r["already"].as_u64(), r["without"].as_u64()), (Some(2), Some(0), Some(1)), "{r}");
        let ids = r["ids"].as_array().unwrap();
        assert_eq!(ids.len(), 2, "{r}");
        assert!(ids.iter().all(|x| x["sheet"] == 0 && x["id"].is_u64()), "{r}");
        assert!(!has_text(&s, "R1") && !has_text(&s, "R2"));
        for d in ["R1", "R2"] {
            let (_, c) = s.project.sch_components().find(|(_, c)| c.designator == d).unwrap();
            assert!(coppercraft_model::param(&c.params, "Tolerance").is_some(), "the parameter stays on the part");
            let (des, comment) = coppercraft_model::sch::component_labels(c);
            assert_eq!((des.text.as_str(), comment.map(|v| v.text)), (d, Some("10k".to_string())), "only the chosen text went");
        }
        let (_, r3) = s.project.sch_components().find(|(_, c)| c.designator == "R3").unwrap();
        assert!(r3.shown.is_none(), "a part without the parameter is left untouched");

        let r = s.run("sch.parameters.show", json!({"name": "Tolerance", "visible": true})).unwrap();
        assert_eq!((r["changed"].as_u64(), r["already"].as_u64(), r["without"].as_u64()), (Some(2), Some(0), Some(1)), "{r}");
        assert!(has_text(&s, "R1") && has_text(&s, "R2"));
        s.undo();
        assert!(!has_text(&s, "R1") && !has_text(&s, "R2"), "one undo step takes the show back");
        s.undo();
        assert!(has_text(&s, "R1") && has_text(&s, "R2"), "and one undo step takes the hide back");
    }

    #[test]
    fn targets_a_sheet_or_the_selection_and_refuses_bad_choices() {
        let mut s = three_parts();
        let r = s.run("sch.parameters.show", json!({"name": "Tolerance", "visible": false, "designators": ["r1"], "sheet": 0})).unwrap_err().to_string();
        assert!(r.contains("give only one"), "{r}");
        let e = s.run("sch.parameters.show", json!({"name": "Nope", "visible": false})).unwrap_err().to_string();
        assert!(e.contains("no part has `Nope`") && e.contains("Value"), "{e}");
        let r = s.run("sch.parameters.show", json!({"name": "Tolerance", "visible": false, "designators": ["R1"]})).unwrap();
        assert_eq!((r["changed"].as_u64(), r["without"].as_u64()), (Some(1), Some(0)), "{r}");
        assert!(!has_text(&s, "R1") && has_text(&s, "R2"));
        let id = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R2")).unwrap().id.0;
        s.run("edit.select", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
        let r = s.run("sch.parameters.show", json!({"name": "Tolerance", "visible": false, "selection": true})).unwrap();
        assert_eq!((r["changed"].as_u64(), r["already"].as_u64(), r["without"].as_u64()), (Some(1), Some(0), Some(0)), "{r}");
        assert!(!has_text(&s, "R2"));
        let r = s.run("sch.parameters.show", json!({"name": "Tolerance", "visible": true, "sheet": 0})).unwrap();
        assert_eq!((r["changed"].as_u64(), r["already"].as_u64(), r["without"].as_u64()), (Some(2), Some(0), Some(1)), "{r}");
        assert!(has_text(&s, "R1") && has_text(&s, "R2"));
    }

    #[test]
    fn a_filter_that_matches_no_part_says_so() {
        let mut s = three_parts();
        s.run("sch.sheet.add", json!({"name": "Empty"})).unwrap();
        let before = (has_text(&s, "R1"), has_text(&s, "R2"));
        for (params, want) in [
            (json!({"name": "Tolerance", "visible": false, "designators": ["R9"]}), "R9"),
            (json!({"name": "Tolerance", "visible": false, "selection": true}), "no selected part"),
            (json!({"name": "Tolerance", "visible": false, "sheet": 1}), "sheet 1"),
            (json!({"name": "Tolerance", "visible": false, "designators": []}), "no designators"),
        ] {
            let e = s.run("sch.parameters.show", params).unwrap_err().to_string();
            assert!(e.contains(want) && !e.contains("no part has `Tolerance`"), "{e}");
        }
        assert!(s.selection.is_empty());
        assert_eq!((has_text(&s, "R1"), has_text(&s, "R2")), before);
    }

    #[test]
    fn bad_designators_are_refused() {
        let mut s = three_parts();
        let before = s.project.clone();
        for ds in [json!([]), json!(["R9"])] {
            let e = s.run("sch.parameters.show", json!({"name": "Tolerance", "visible": false, "designators": ds})).unwrap_err().to_string();
            assert!(e.contains("empty") || e.contains("R9"), "{ds}: {e}");
            assert_eq!(s.project, before);
        }
    }
}
