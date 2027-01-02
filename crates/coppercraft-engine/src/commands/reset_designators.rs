//! Tools > Annotation > Reset Schematic Designators and Reset Duplicate Schematic Designators:
//! put designators back to their prefix and `?` so `sch.tools.annotate` can number them again.

use crate::{no_params, Command, Session};
use coppercraft_model::sch;
use serde_json::{Value, json};
use std::collections::HashMap;

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_RESET_DESIGNATORS, &SCH_RESET_DUPLICATES, &SCH_FORCE_ANNOTATE]
}

/// "R12" -> "R?"; designators that are already unnumbered stay as they are.
pub(super) fn unnumbered(designator: &str) -> Option<String> {
    if designator.is_empty() || designator.contains('?') {
        return None;
    }
    let prefix = super::annotate::prefix(designator);
    (!prefix.is_empty()).then(|| format!("{prefix}?"))
}

/// Reset the designators picked by `pick(sheet, item, component)`; returns the old names.
fn reset(s: &mut Session, mut pick: impl FnMut(usize, usize, &sch::Component) -> bool) -> Value {
    let mut changed: Vec<String> = vec![];
    for (si, sheet) in s.project.sheets.iter_mut().enumerate() {
        for (i, item) in sheet.items.iter_mut().enumerate() {
            let sch::Kind::Component(c) = &mut item.kind else { continue };
            let new = unnumbered(&c.designator);
            let named: Vec<String> = c.attrs.channels.values().filter(|ch| ch.designator != c.designator).map(|ch| ch.designator.clone()).collect();
            if new.is_none() && named.is_empty() {
                continue;
            }
            if super::annotate::locked(c) {
                continue;
            }
            if pick(si, i, c) {
                match new {
                    Some(new) => changed.push(std::mem::replace(&mut c.designator, new)),
                    None => changed.extend(named),
                }
                c.attrs.channels.clear();
            }
        }
    }
    json!({"reset": changed.len(), "was": changed})
}

cmd!(SCH_RESET_DESIGNATORS, "sch.tools.annotation.reset_schematic_designators", "Reset Schematic Designators", "Take every numbered designator back to its prefix and `?` (R12 -> R?), on every sheet. Run sch.tools.annotate afterwards to number them again from 1.", edits: true,
    example: json!({}),
    run: |s, v| {
        no_params("sch.tools.annotation.reset_schematic_designators", v)?;
        Ok(reset(s, |_, _, _| true))
    });

cmd!(SCH_FORCE_ANNOTATE, "sch.tools.annotation.force_annotate_all_schematics", "Force Annotate All Schematics", "Number every part again from 1, ignoring the designators they have now: Annotate with `only: all` (it takes the same options: order, start_index, suffix, sheets, preview). One undo step. The board follows on the next Update PCB.", edits: true,
    example: json!({}),
    run: |s, v| {
        // The same run as Annotate with every unlocked part wanted, so the options (order, start index, suffix, sheets) apply.
        let mut v = v;
        if let Some(o) = v.as_object_mut() {
            o.insert("only".into(), json!("all"));
        }
        (super::SCH_ANNOTATE.run)(s, v)
    });

cmd!(SCH_RESET_DUPLICATES, "sch.tools.annotation.reset_duplicate_schematic_designators", "Reset Duplicate Schematic Designators", "Where two parts share a designator, keep it on the locked part when one shares it, otherwise on the first (top sheet, then top to bottom, left to right), and take the unlocked others back to prefix and `?`. Units of one multi-unit part sharing a designator are not duplicates. Run sch.tools.annotate afterwards.", edits: true,
    example: json!({}),
    run: |s, v| {
        no_params("sch.tools.annotation.reset_duplicate_schematic_designators", v)?;
        // Reading order: sheet, then top to bottom, then left to right. A locked designator keeps its name, so it owns one even lower down.
        let mut all: Vec<(usize, usize, i64, i64, bool)> = vec![];
        for (si, sheet) in s.project.sheets.iter().enumerate() {
            for (i, it) in sheet.items.iter().enumerate() {
                if let sch::Kind::Component(c) = &it.kind {
                    all.push((si, i, -c.placement.at.y, c.placement.at.x, super::annotate::locked(c)));
                }
            }
        }
        all.sort_by_key(|&(si, _, y, x, locked)| (!locked, si, y, x));
        // Per designator: the part (library id) that owns it and the units it already has.
        let mut owner: HashMap<String, (String, Vec<u32>)> = HashMap::new();
        let mut dup: std::collections::HashSet<(usize, usize)> = Default::default();
        for (si, i, _, _, _) in all {
            let sch::Kind::Component(c) = &s.project.sheets[si].items[i].kind else { continue };
            if c.designator.is_empty() || c.designator.contains('?') {
                continue;
            }
            match owner.get_mut(&c.designator) {
                None => {
                    owner.insert(c.designator.clone(), (c.lib_ref.clone(), vec![c.part]));
                }
                Some((lib, parts)) if *lib == c.lib_ref && c.part_count > 1 && !parts.contains(&c.part) => parts.push(c.part),
                Some(_) => {
                    dup.insert((si, i));
                }
            }
        }
        Ok(reset(s, |si, i, _| dup.contains(&(si, i))))
    });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::push_sch;
    use coppercraft_model::geom::{Placement, pt};

    fn comp(d: &str, lib: &str, part: u32, count: u32, y: i64) -> sch::Kind {
        sch::Kind::Component(sch::Component {
            designator: d.into(), part, part_count: count, placement: Placement { at: pt(0, y), ..Default::default() }, symbol: Default::default(),
            lib_ref: lib.into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default(),
        })
    }

    fn names(s: &Session) -> Vec<String> {
        s.project.sch_components().map(|(_, c)| c.designator.clone()).collect()
    }

    fn setup() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        // R1 twice (the upper one is first in reading order), an op-amp's two units, a lone C4, an unnumbered R?.
        for (d, lib, part, count, y) in [("R1", "RES", 1, 1, 0), ("R1", "RES", 1, 1, 10), ("U1", "OPA", 1, 2, 20), ("U1", "OPA", 2, 2, 30), ("C4", "CAP", 1, 1, 40), ("R?", "RES", 1, 1, 50)] {
            push_sch(&mut s, 0, comp(d, lib, part, count, y)).unwrap();
        }
        s
    }

    #[test]
    fn reset_all_then_annotate_renumbers() {
        let mut s = setup();
        let r = s.run("sch.tools.annotation.reset_schematic_designators", json!({})).unwrap();
        assert_eq!(r["reset"], 5);
        assert_eq!(names(&s), ["R?", "R?", "U?", "U?", "C?", "R?"]);
        s.undo();
        assert_eq!(names(&s), ["R1", "R1", "U1", "U1", "C4", "R?"]);
    }

    #[test]
    fn force_annotate_numbers_from_one() {
        let mut s = setup();
        let r = s.run("sch.tools.annotation.force_annotate_all_schematics", json!({})).unwrap();
        assert!(r["annotated"].as_u64().unwrap_or(0) >= 3, "{r}");
        let n = names(&s);
        assert!(n.iter().all(|d| !d.contains('?')), "{n:?}");
        assert!(n.contains(&"R1".to_string()) && n.contains(&"R2".to_string()) && n.contains(&"R3".to_string()) && n.contains(&"C1".to_string()), "{n:?}");
        s.undo();
        assert_eq!(names(&s), ["R1", "R1", "U1", "U1", "C4", "R?"], "one undo step");
    }

    fn repeated_sheet(first: &str, second: &str) -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Channel"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": first})).unwrap();
        let a = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "child_sheet": "Channel"})).unwrap()["id"].as_u64().unwrap();
        let b = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "3000mil"], "child_sheet": "Channel"})).unwrap()["id"].as_u64().unwrap();
        let part = s.project.sheets[1].items.iter().find_map(|i| match &i.kind { sch::Kind::Component(_) => Some(i.id.0), _ => None }).unwrap();
        for item in &mut s.project.sheets[1].items {
            if let sch::Kind::Component(c) = &mut item.kind {
                c.attrs.channels.insert(format!("{}/{part}", a.max(b)), sch::ChannelPart { designator: second.into(), part: 1 });
            }
        }
        s
    }

    fn expanded_names(s: &Session) -> Vec<String> {
        let design = coppercraft_connect::channels::expand(&s.project);
        let mut names: Vec<String> = design.project.sch_components().map(|(_, c)| c.designator.clone()).collect();
        names.sort();
        names
    }

    #[test]
    fn resetting_designators_takes_back_every_channel_of_a_repeated_sheet() {
        let mut s = repeated_sheet("R10", "R20");
        assert_eq!(expanded_names(&s), ["R10", "R20"]);
        s.run("sch.tools.annotation.reset_schematic_designators", json!({})).unwrap();
        assert_eq!(expanded_names(&s), ["R?", "R?"]);
    }

    #[test]
    fn resetting_takes_back_a_numbered_channel_when_the_drawn_part_is_already_unnumbered() {
        let mut s = repeated_sheet("R?", "R20");
        assert_eq!(expanded_names(&s), ["R20", "R?"]);
        s.run("sch.tools.annotation.reset_schematic_designators", json!({})).unwrap();
        assert_eq!(expanded_names(&s), ["R?", "R?"]);
    }

    #[test]
    fn reset_duplicates_keeps_a_locked_designator_even_below_an_unlocked_one() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        push_sch(&mut s, 0, comp("R1", "RES", 1, 1, 0)).unwrap();
        push_sch(&mut s, 0, comp("R1", "RES", 1, 1, 10)).unwrap();
        for item in &mut s.project.sheets[0].items {
            if let sch::Kind::Component(c) = &mut item.kind && c.placement.at.y == 0 {
                c.params.push(coppercraft_model::Param { name: "DesignatorLocked".into(), value: "true".into() });
            }
        }
        let r = s.run("sch.tools.annotation.reset_duplicate_schematic_designators", json!({})).unwrap();
        assert_eq!(r["reset"], 1, "{r}");
        assert_eq!(names(&s), ["R1", "R?"]);
        s.run("sch.tools.annotate", json!({})).unwrap();
        assert_eq!(names(&s), ["R1", "R2"]);
    }

    #[test]
    fn reset_duplicates_keeps_the_first_and_the_units() {
        let mut s = setup();
        let r = s.run("sch.tools.annotation.reset_duplicate_schematic_designators", json!({})).unwrap();
        assert_eq!(r["reset"], 1);
        // y = 10 is higher up (Y is up) than y = 0, so the first one in reading order is the second pushed.
        assert_eq!(names(&s), ["R?", "R1", "U1", "U1", "C4", "R?"]);
        s.undo();
        assert_eq!(names(&s), ["R1", "R1", "U1", "U1", "C4", "R?"]);
    }
}
