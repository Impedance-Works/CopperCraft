//! Tools > Annotate Schematics: number designators in a chosen order, with a start index, a
//! suffix, a sheet scope and a proposed change list.

use crate::{Error, Session, params};
use coppercraft_model::sch;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

/// The four Altium orders of processing (Y is up, so "up" is a larger y).
#[derive(Clone, Copy, Deserialize, Default, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    UpThenAcross,
    DownThenAcross,
    AcrossThenUp,
    #[default]
    AcrossThenDown,
}

impl Order {
    fn key(self, x: i64, y: i64) -> (i64, i64) {
        match self {
            Self::UpThenAcross => (x, y),
            Self::DownThenAcross => (x, -y),
            Self::AcrossThenUp => (y, x),
            Self::AcrossThenDown => (-y, x),
        }
    }
}

#[derive(Clone, Copy, Deserialize, Default, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Only {
    /// Parts whose designator still ends in `?`.
    #[default]
    Unannotated,
    /// Every part that is not locked, numbered again.
    All,
    /// Every part that is not locked put back to its prefix and `?`, without numbering (Altium: Reset All).
    Reset,
}

#[derive(Deserialize)]
#[serde(default)]
pub struct Opts {
    pub order: Order,
    pub start_index: u32,
    pub suffix: String,
    /// Sheet indices to annotate; empty means every sheet.
    pub sheets: Vec<usize>,
    pub only: Only,
    /// Plan the change list without applying it.
    pub preview: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Self { order: Order::default(), start_index: 1, suffix: String::new(), sheets: vec![], only: Only::default(), preview: false }
    }
}

/// A part whose designator is locked keeps it (Altium: Lock Designators).
pub fn locked(c: &sch::Component) -> bool {
    coppercraft_model::param(&c.params, "DesignatorLocked").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "T")
}

/// Prefix of a designator: drop `?`, a numbered tail and any letter suffix after the number.
pub fn prefix(d: &str) -> String {
    let d = d.trim_end_matches('?');
    let lettered = d.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let d = if lettered.ends_with(|c: char| c.is_ascii_digit()) { lettered } else { d };
    d.trim_end_matches(|c: char| c.is_ascii_digit()).to_string()
}

/// (sheet, item index, new designator) for each part the options would change.
pub fn plan(project: &coppercraft_model::Project, o: &Opts) -> Vec<(usize, usize, String)> {
    let in_scope = |si: usize| o.sheets.is_empty() || o.sheets.contains(&si);
    if o.only == Only::Reset {
        let mut out = vec![];
        for (si, sheet) in project.sheets.iter().enumerate().filter(|(si, _)| in_scope(*si)) {
            for (i, item) in sheet.items.iter().enumerate() {
                if let sch::Kind::Component(c) = &item.kind
                    && !locked(c)
                    && !c.designator.contains('?')
                    && !prefix(&c.designator).is_empty()
                {
                    out.push((si, i, format!("{}?", prefix(&c.designator))));
                }
            }
        }
        return out;
    }
    let strip = prefix;
    let wanted = |c: &sch::Component| !locked(c) && (o.only == Only::All || c.designator.ends_with('?'));
    // Names that stay are taken; the rest are numbered in reading order, sheet by sheet.
    let mut used: HashSet<String> = HashSet::new();
    let mut todo: Vec<(usize, usize, (i64, i64))> = vec![];
    for (si, sheet) in project.sheets.iter().enumerate() {
        for (i, item) in sheet.items.iter().enumerate() {
            let sch::Kind::Component(c) = &item.kind else { continue };
            // Channels keep the numbers they have, unless everything is numbered again.
            if o.only == Only::Unannotated || locked(c) || !in_scope(si) {
                used.extend(c.attrs.channels.values().map(|ch| ch.designator.clone()).filter(|d| !d.ends_with('?')));
            }
            if in_scope(si) && wanted(c) {
                todo.push((si, i, o.order.key(c.placement.at.x, c.placement.at.y)));
            } else {
                used.insert(c.designator.clone());
            }
        }
    }
    todo.sort_by_key(|t| (t.0, t.2));
    // Units of one multi-unit part (U?A, U?B, or units already sharing U3) share a number.
    let mut groups: Vec<(String, String, Vec<u32>, String)> = vec![];
    // Units already sharing a designator (U3 twice): (designator, lib_ref, units seen, new name). A unit joins one only if it is a different unit of the same part.
    let mut kept: Vec<(String, String, Vec<u32>, String)> = vec![];
    let mut out = vec![];
    for (si, i, _) in todo {
        let sch::Kind::Component(c) = &project.sheets[si].items[i].kind else { continue };
        let numbered = !c.designator.ends_with('?');
        if numbered && c.part_count > 1 && let Some(k) = kept.iter_mut().find(|k| k.0 == c.designator && k.1 == c.lib_ref && !k.2.contains(&c.part) && k.2.len() < c.part_count as usize) {
            k.2.push(c.part);
            out.push((si, i, k.3.clone()));
            continue;
        }
        let prefix = strip(&c.designator);
        let open = (!numbered && c.part_count > 1).then(|| groups.iter().position(|g| g.0 == prefix && g.1 == c.lib_ref && !g.2.contains(&c.part) && g.2.len() < c.part_count as usize)).flatten();
        let name = match open {
            Some(g) => {
                groups[g].2.push(c.part);
                groups[g].3.clone()
            }
            None => {
                let k = (u64::from(o.start_index)..).find(|k| !used.contains(&format!("{prefix}{k}{}", o.suffix))).unwrap_or(u64::from(o.start_index));
                let name = format!("{prefix}{k}{}", o.suffix);
                used.insert(name.clone());
                if c.part_count > 1 {
                    groups.push((prefix, c.lib_ref.clone(), vec![c.part], name.clone()));
                }
                if numbered && c.part_count > 1 {
                    kept.push((c.designator.clone(), c.lib_ref.clone(), vec![c.part], name.clone()));
                }
                name
            }
        };
        out.push((si, i, name));
    }
    out.retain(|(si, i, n)| matches!(&project.sheets[*si].items[*i].kind, sch::Kind::Component(c) if &c.designator != n));
    out
}

pub fn run(s: &mut Session, v: Value) -> Result<Value, Error> {
    let o: Opts = params("sch.tools.annotate", v).map_err(|e| match e {
        Error::Params { msg, .. } => Error::Refused(format!("sch.tools.annotate: {msg} (order: up_then_across, down_then_across, across_then_up, across_then_down; only: unannotated, reset, all)")),
        e => e,
    })?;
    if let Some(&bad) = o.sheets.iter().find(|&&i| i >= s.project.sheets.len()) {
        return Err(Error::Refused(format!("no sheet {bad} (the project has {} sheets)", s.project.sheets.len())));
    }
    let plan = plan(&s.project, &o);
    let mut changes = vec![];
    for (si, i, new) in &plan {
        let item = &mut s.project.sheets[*si].items[*i];
        let id = item.id.0;
        let sch::Kind::Component(c) = &mut item.kind else { continue };
        let from = sch::part_designator(c);
        let old = std::mem::replace(&mut c.designator, new.clone());
        let old_channels = c.attrs.channels.clone();
        forget_channels(c, o.only);
        changes.push(json!({"sheet": si, "id": id, "from": from, "to": sch::part_designator(c)}));
        if o.preview {
            c.designator = old;
            c.attrs.channels = old_channels;
        }
    }
    if !o.preview {
        clear_channels(s, &o);
    }
    Ok(json!({"annotated": plan.len(), "changes": changes, "preview": o.preview}))
}

/// Drop the channel names that numbering replaces: those without a number, or all of them when
/// everything is numbered again or reset. A channel without a name is called after the drawn part.
fn forget_channels(c: &mut sch::Component, only: Only) {
    c.attrs.channels.retain(|_, ch| only == Only::Unannotated && !ch.designator.ends_with('?'));
}

fn clear_channels(s: &mut Session, o: &Opts) {
    let in_scope = |si: usize| o.sheets.is_empty() || o.sheets.contains(&si);
    for (_, sheet) in s.project.sheets.iter_mut().enumerate().filter(|(si, _)| in_scope(*si)) {
        for item in &mut sheet.items {
            let sch::Kind::Component(c) = &mut item.kind else { continue };
            if locked(c) || c.attrs.channels.is_empty() {
                continue;
            }
            let drop = match o.only {
                Only::All => true,
                Only::Unannotated => !c.designator.is_empty() && !c.designator.ends_with('?') && c.attrs.channels.values().any(|ch| ch.designator.ends_with('?')),
                Only::Reset => c.designator.contains('?') && c.attrs.channels.values().any(|ch| ch.designator != c.designator),
            };
            if drop {
                forget_channels(c, o.only);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::sch;
    use serde_json::json;

    /// Parts A (0,1000) B (1000,1000) C (0,0) D (1000,0) mil, all `R?`, in that order on the sheet.
    fn grid() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        for (x, y) in [(0, 1000), (1000, 1000), (0, 0), (1000, 0)] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), format!("{y}mil")], "designator": "R?"})).unwrap();
        }
        s
    }

    fn names(s: &Session) -> Vec<String> {
        s.project.sch_components().map(|(_, c)| c.designator.clone()).collect()
    }

    #[test]
    fn each_order_numbers_the_same_grid_differently() {
        // Documented: [A top-left, B top-right, C bottom-left, D bottom-right].
        for (order, want) in [
            ("across_then_down", ["R1", "R2", "R3", "R4"]),
            ("across_then_up", ["R3", "R4", "R1", "R2"]),
            ("down_then_across", ["R1", "R3", "R2", "R4"]),
            ("up_then_across", ["R2", "R4", "R1", "R3"]),
        ] {
            let mut s = grid();
            s.run("sch.tools.annotate", json!({"order": order})).unwrap();
            assert_eq!(names(&s), want, "{order}");
        }
    }

    #[test]
    fn reset_takes_unlocked_designators_back_to_a_question_mark() {
        let mut s = grid();
        s.run("sch.tools.annotate", json!({})).unwrap();
        s.run("sch.set_param", json!({"designator": "R1", "name": "DesignatorLocked", "value": "true"})).unwrap();
        let r = s.run("sch.tools.annotate", json!({"only": "reset", "preview": true})).unwrap();
        assert_eq!(r["annotated"], 3);
        assert_eq!(names(&s), ["R1", "R2", "R3", "R4"], "a preview changes nothing");
        s.run("sch.tools.annotate", json!({"only": "reset"})).unwrap();
        assert_eq!(names(&s), ["R1", "R?", "R?", "R?"]);
        s.undo();
        assert_eq!(names(&s), ["R1", "R2", "R3", "R4"]);
    }

    #[test]
    fn start_index_suffix_lock_and_scope() {
        let mut s = grid();
        let r = s.run("sch.tools.annotate", json!({"start_index": 10, "suffix": "x", "preview": true})).unwrap();
        assert_eq!(r["annotated"], 4);
        assert_eq!(r["changes"][0]["to"], "R10x");
        assert_eq!(names(&s), ["R?"; 4], "a preview changes nothing");
        s.run("sch.tools.annotate", json!({"start_index": 10, "suffix": "x"})).unwrap();
        assert_eq!(names(&s), ["R10x", "R11x", "R12x", "R13x"]);
        // Lock the first part and renumber everything: it keeps its name, the others avoid it.
        for item in &mut s.project.sheets[0].items {
            if let coppercraft_model::sch::Kind::Component(c) = &mut item.kind
                && c.designator == "R10x"
            {
                c.params.push(coppercraft_model::Param { name: "DesignatorLocked".into(), value: "true".into() });
            }
        }
        s.run("sch.tools.annotate", json!({"only": "all", "start_index": 10, "suffix": "x"})).unwrap();
        assert_eq!(names(&s), ["R10x", "R11x", "R12x", "R13x"]);
        s.run("sch.tools.annotate", json!({"only": "all"})).unwrap();
        assert_eq!(names(&s), ["R10x", "R1", "R2", "R3"]);
        // A scope of a sheet that does not exist is refused with the fix.
        assert!(s.run("sch.tools.annotate", json!({"sheets": [5]})).unwrap_err().to_string().contains("no sheet 5"));
    }

    /// A sheet used twice, with the second channel's own designator as KiCad import records it.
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
    fn annotating_a_part_of_a_repeated_sheet_numbers_every_channel() {
        let mut s = repeated_sheet("R?", "R?");
        s.run("sch.tools.annotate", json!({"preview": true})).unwrap();
        assert_eq!(expanded_names(&s), ["R?", "R?"], "a preview changes nothing");
        s.run("sch.tools.annotate", json!({})).unwrap();
        assert_eq!(expanded_names(&s), ["R1.1", "R1.2"]);
    }

    #[test]
    fn forced_annotation_drops_channel_names_even_when_the_drawn_name_stays() {
        let mut p = repeated_sheet("R10", "R20");
        p.run("sch.tools.annotate", json!({"only": "all", "preview": true})).unwrap();
        assert_eq!(expanded_names(&p), ["R10", "R20"], "a preview changes nothing");
        let mut s = repeated_sheet("R1", "R20");
        s.run("sch.tools.annotation.force_annotate_all_schematics", json!({})).unwrap();
        assert_eq!(expanded_names(&s), ["R1.1", "R1.2"]);
    }

    #[test]
    fn annotating_an_unnumbered_channel_keeps_the_drawn_number() {
        let mut s = repeated_sheet("R10", "R?");
        s.run("sch.tools.annotate", json!({})).unwrap();
        assert_eq!(expanded_names(&s), ["R10.1", "R10.2"]);
    }

    /// Three channels: numbering the third leaves the second's own number alone.
    #[test]
    fn annotating_one_unnumbered_channel_keeps_the_numbers_of_the_others() {
        for (drawn, want) in [("R10", ["R10", "R10.3", "R20"]), ("R?", ["R1", "R1.3", "R20"])] {
            let mut s = repeated_sheet(drawn, "R20");
            let c = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "1000mil"], "child_sheet": "Channel"})).unwrap()["id"].as_u64().unwrap();
            for item in &mut s.project.sheets[1].items {
                let id = item.id.0;
                if let sch::Kind::Component(part) = &mut item.kind {
                    part.attrs.channels.insert(format!("{c}/{id}"), sch::ChannelPart { designator: "R?".into(), part: 1 });
                }
            }
            s.run("sch.tools.annotate", json!({})).unwrap();
            assert_eq!(expanded_names(&s), want, "drawn as {drawn}");
        }
    }

    #[test]
    fn a_new_number_is_not_one_a_channel_has() {
        let mut s = repeated_sheet("R10", "R1");
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R?"})).unwrap();
        s.run("sch.tools.annotate", json!({})).unwrap();
        assert_eq!(expanded_names(&s), ["R1", "R10", "R2"]);
    }

    #[test]
    fn resetting_with_annotate_unnumbers_the_drawn_part_and_its_channels() {
        let mut s = repeated_sheet("R?", "R20");
        s.run("sch.tools.annotate", json!({"only": "reset"})).unwrap();
        assert_eq!(expanded_names(&s), ["R?", "R?"]);
    }

    #[test]
    fn a_start_index_at_the_u32_limit_gives_each_part_its_own_number() {
        let mut s = grid();
        let r = s.run("sch.tools.annotate", json!({"start_index": 4_294_967_295_u32})).unwrap();
        assert_eq!(r["annotated"], 4);
        assert_eq!(names(&s), ["R4294967295", "R4294967296", "R4294967297", "R4294967298"]);
    }

    #[test]
    fn numbered_units_of_one_part_share_a_number_when_everything_is_renumbered() {
        use coppercraft_model::{geom::{Placement, pt}, sch};
        let comp = |d: &str, lib: &str, part: u32, count: u32, y: i64| sch::Kind::Component(sch::Component {
            designator: d.into(), part, part_count: count, placement: Placement { at: pt(0, y), ..Default::default() }, symbol: Default::default(),
            lib_ref: lib.into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default(),
        });
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        // Op-amp units A and B both say U1; two separate resistors both say R1; two other op-amps (same library part) clash on U2, each with its own A and B.
        for (d, lib, part, count, y) in [("U1", "OPA", 1, 2, 0), ("U1", "OPA", 2, 2, 10), ("R1", "RES", 1, 1, 20), ("R1", "RES", 1, 1, 30), ("U2", "OPA", 1, 2, 40), ("U2", "OPA", 2, 2, 50), ("U2", "OPA", 1, 2, 60), ("U2", "OPA", 2, 2, 70)] {
            crate::commands::push_sch(&mut s, 0, comp(d, lib, part, count, y)).unwrap();
        }
        s.run("sch.tools.annotate", json!({"only": "all", "order": "across_then_down"})).unwrap();
        let n = names(&s);
        assert_eq!(n[0], n[1], "units A and B share a number: {n:?}");
        assert_ne!(n[2], n[3], "two separate resistors get different names: {n:?}");
        // The four U2 units are two op-amps, not one: pairs share, the pairs differ.
        let u2 = &n[4..];
        assert!(u2.iter().collect::<std::collections::HashSet<_>>().len() == 2, "{n:?}");
        assert!(n.iter().filter(|d| d.starts_with('U')).collect::<std::collections::HashSet<_>>().len() == 3, "three op-amps, three numbers: {n:?}");
    }
    #[test]
    fn a_huge_start_index_does_not_repeat_a_number() {
        let mut s = grid();
        let r = s.run("sch.tools.annotate", json!({"start_index": 4_294_967_295_u32})).unwrap();
        assert_eq!(r["annotated"], 4);
        let n = names(&s);
        assert_eq!(n.iter().collect::<std::collections::HashSet<_>>().len(), 4, "{n:?}");
        assert_eq!((n[0].as_str(), n[1].as_str()), ("R4294967295", "R4294967296"));
    }

}
