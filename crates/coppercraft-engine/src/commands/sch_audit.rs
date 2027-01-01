//! Schematic Tools menu: find a component, number sheets, the footprint table, the component rule
//! check, swapping a part for another and resetting unique identifiers.

use super::sheets::set_param;
use crate::{no_params, Command, Error, Result, Sel, Session, params};
use coppercraft_model::sch;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn all() -> Vec<&'static Command> {
    vec![&FIND_COMPONENT, &NUMBER_SHEETS, &FOOTPRINT_MANAGER, &FOOTPRINT_SET, &FOOTPRINT_CANDIDATES, &RULE_CHECK, &SWAP_PARTS, &RESET_UNIQUE_IDS]
}

/// Every schematic component with where it is: (sheet index, item id, component).
fn comps(s: &Session) -> Vec<(usize, u64, &sch::Component)> {
    s.project.sheets.iter().enumerate().flat_map(|(si, sh)| sh.items.iter().filter_map(move |i| match &i.kind {
        sch::Kind::Component(c) => Some((si, i.id.0, c)),
        _ => None,
    })).collect()
}

/// Case-insensitive match with `*` as a wildcard; without one, a substring match.
fn matches(pattern: &str, text: &str) -> bool {
    fn glob(p: &[char], t: &[char]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some(('*', rest)) => (0..=t.len()).any(|k| glob(rest, &t[k..])),
            Some((c, rest)) => t.first() == Some(c) && glob(rest, &t[1..]),
        }
    }
    let (p, t) = (pattern.to_lowercase(), text.to_lowercase());
    if !p.contains('*') { return t.contains(&p) }
    glob(&p.chars().collect::<Vec<_>>(), &t.chars().collect::<Vec<_>>())
}

cmd!(FIND_COMPONENT, "sch.tools.find_component", "Find Component", "Find components whose designator, library part, value, MPN or description matches `query` (case does not matter; `*` is a wildcard, otherwise any part of the text matches). The matches become the selection (unless `select` is false). Returns each one's sheet and position, and `focus`, the first match's sheet and point, for a view to jump to.", edits: false, effect: Selects,
    example: json!({"query": "R1*"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { query: String, #[serde(default = "yes")] select: bool }
        fn yes() -> bool { true }
        let a: A = params("sch.tools.find_component", v)?;
        if a.query.trim().is_empty() {
            return Err(Error::Refused("give a `query`: part of a designator, value, MPN or library part".into()));
        }
        let q = a.query.trim();
        let found: Vec<(usize, u64, Value)> = comps(s).into_iter().filter(|(_, _, c)| {
            let texts = [c.designator.as_str(), c.lib_ref.as_str(), c.description.as_str(), coppercraft_model::param(&c.params, "Value").unwrap_or(""), coppercraft_model::param(&c.params, "MPN").unwrap_or("")];
            texts.iter().any(|t| !t.is_empty() && matches(q, t))
        }).map(|(si, id, c)| (si, id, json!({"sheet": si, "sheet_name": s.project.sheets[si].name, "id": id, "designator": c.designator, "part": c.lib_ref, "at": [c.placement.at.x, c.placement.at.y]}))).collect();
        if a.select {
            s.selection = found.iter().map(|(sheet, id, _)| Sel::Sheet { sheet: *sheet, id: *id }).collect();
        }
        let list: Vec<Value> = found.into_iter().map(|f| f.2).collect();
        let focus = list.first().map(|f| json!({"sheet": f["sheet"], "at": f["at"]}));
        Ok(json!({"count": list.len(), "matches": list, "focus": focus}))
    });

cmd!(NUMBER_SHEETS, "sch.tools.annotation.number_schematic_sheets", "Number Schematic Sheets", "Give every sheet its number: the sheet parameters `SheetNumber` and `SheetTotal` that title blocks show. `order` is project (the order of the sheet tabs, the default) or name; `start` is the first number (default 1).", edits: true,
    example: json!({"order": "project", "start": 1}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { order: Option<String>, start: Option<u32> }
        let a: A = params("sch.tools.annotation.number_schematic_sheets", v)?;
        let mut order: Vec<usize> = (0..s.project.sheets.len()).collect();
        match a.order.as_deref().unwrap_or("project") {
            "project" => {}
            "name" => order.sort_by_key(|&i| s.project.sheets[i].name.to_lowercase()),
            other => return Err(Error::Refused(format!("`order` is project or name, not `{other}`"))),
        }
        let start = a.start.unwrap_or(1).max(1);
        let total = start as usize - 1 + order.len();
        let mut numbered = vec![];
        for (k, &i) in order.iter().enumerate() {
            let sh = &mut s.project.sheets[i];
            let n = (start as usize + k).to_string();
            set_param(&mut sh.params, "SheetNumber", n.clone());
            set_param(&mut sh.params, "SheetTotal", total.to_string());
            numbered.push(json!({"sheet": i, "name": sh.name, "number": n}));
        }
        Ok(json!({"total": total, "sheets": numbered}))
    });

/// The footprint a component uses now, blank when none.
fn footprint_of(c: &sch::Component) -> &str {
    c.footprints.first().map_or("", String::as_str)
}

/// The footprint a component gets on the board: the sheet's, or its library part's when the sheet
/// names none (the part was given one after it was placed). Blank when there is none.
fn footprint_now<'a>(s: &'a Session, c: &'a sch::Component) -> &'a str {
    match footprint_of(c) {
        "" => s.library.get(&c.lib_ref).map_or("", |p| &p.footprint.name),
        name => name,
    }
}

cmd!(FOOTPRINT_MANAGER, "sch.tools.footprint_manager", "Footprint Manager", "The table of every schematic component and its footprint: designator, library part, value, footprint, sheet, whether the part is on a board yet and whether the footprint is a known one (`in_library`). Change one with sch.tools.footprint_manager.set. Returns `rows` and the count with no footprint (`missing`), leaving out parts marked as not on the board.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("sch.tools.footprint_manager", v)?;
        let known: Vec<String> = s.library.parts.iter().chain(s.footprints.iter().map(|f| &f.part)).map(|p| p.footprint.name.to_lowercase()).collect();
        let on_board = |d: &str| s.project.boards.iter().any(|b| b.components.iter().any(|c| c.designator == d));
        let mut rows: Vec<Value> = comps(s).into_iter().map(|(si, id, c)| json!({
            "sheet": si, "id": id, "designator": c.designator, "part": c.lib_ref,
            "value": coppercraft_model::params::comment(c).unwrap_or_default(), "footprint": footprint_now(s, c),
            "in_library": !footprint_now(s, c).is_empty() && known.contains(&footprint_now(s, c).to_lowercase()), "on_board": on_board(&c.designator),
        })).collect();
        rows.sort_by(|a, b| a["designator"].as_str().cmp(&b["designator"].as_str()));
        let missing = comps(s).iter().filter(|(_, _, c)| c.attrs.kind.on_board() && footprint_now(s, c).is_empty()).count();
        Ok(json!({"count": rows.len(), "missing": missing, "rows": rows}))
    });

pub(super) fn selected_footprint_parts<'a>(s: &'a Session, designators: &[String]) -> Result<Vec<(&'a sch::Component, BTreeSet<&'a str>)>> {
    if designators.is_empty() {
        return Err(Error::Refused("give `designators`, the components to change or find footprints for".into()));
    }
    let placed = comps(s);
    designators.iter().map(|designator| {
        let units: Vec<_> = placed.iter().map(|(_, _, c)| *c).filter(|c| c.designator == *designator).collect();
        let Some(&first) = units.first() else {
            return Err(Error::Refused(format!("no component {designator} in the schematic")));
        };
        let pin_names = |unit: &'a sch::Component| unit.symbol.pins.iter().filter(move |p| p.part == 0 || p.part == unit.part)
            .map(|p| p.number.as_str()).filter(|name| !name.is_empty());
        let mut pins: BTreeSet<_> = units.iter().flat_map(|unit| pin_names(unit)).collect();
        if let Some(part) = s.library.get(&first.lib_ref) {
            for (index, symbol) in part.units.iter().take(first.part_count as usize).enumerate() {
                let number = index as u32 + 1;
                if !units.iter().any(|unit| unit.part == number) {
                    pins.extend(symbol.pins.iter().map(|p| p.number.as_str()).filter(|name| !name.is_empty()));
                }
            }
        }
        Ok((first, pins))
    }).collect()
}

cmd!(FOOTPRINT_CANDIDATES, "sch.tools.footprint_manager.candidates", "Footprints That Fit", "The library footprints that could go on the components named in `designators`: its named pads are exactly their pin numbers (every unit of a multi-unit part; unnamed mounting pads do not count), so a resistor is offered two-pad footprints, never an IC. The current footprint comes first. `query` narrows them with library.search words, best match first. Returns `footprints` [{footprint, part (a library part that uses it), pads, current}]; give its `part` to sch.tools.footprint_manager.set, as two footprints with different pads can have one name.", edits: false, effect: Reads,
    example: json!({"designators": ["R1"], "query": "0805"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { designators: Vec<String>, #[serde(default)] query: String }
        let a: A = params("sch.tools.footprint_manager.candidates", v)?;
        let selected = selected_footprint_parts(s, &a.designators)?;
        let pins = selected.first().map_or(0, |(_, pins)| pins.len());
        // One entry for each footprint: parts share one, but a name can have several, with
        // different pads.
        let all: std::collections::HashMap<String, Vec<Vec<&coppercraft_parts::Part>>> = super::footprint::by_name(s, |_| true).into_iter().map(|(n, v)| (n, super::footprint::by_pads(&v))).collect();
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<Value> = vec![];
        let hits = s.library.hits(&a.query).into_iter().map(|i| &s.library.parts[i]);
        for part in hits.chain(s.footprints.iter().map(|f| &f.part).filter(|p| p.score(&a.query).is_some())) {
            let name = part.footprint.name.to_lowercase();
            // None for a part that another with its id stands before.
            let Some((g, group)) = all.get(&name).and_then(|v| v.iter().enumerate().find(|(_, g)| g.iter().any(|p| std::ptr::eq(*p, part)))) else { continue };
            if !seen.insert((name, g)) {
                continue;
            }
            let applied = group[group.len() - 1];
            let fp = &applied.footprint;
            if selected.iter().any(|(_, needed)| !fp.fits(needed)) {
                continue;
            }
            let current = selected.iter().any(|(c, _)| footprint_now(s, c).eq_ignore_ascii_case(&fp.name) && super::choosefp::land(s, c).is_none_or(|p| super::choosefp::same_pads(&p.footprint, fp)));
            out.push(json!({"footprint": fp.name, "part": applied.id, "pads": fp.pad_names().len(), "current": current}));
        }
        // The current footprint first; a stable sort keeps the search's order after it.
        out.sort_by_key(|o| !o["current"].as_bool().unwrap_or(false));
        let footprints = out;
        Ok(json!({"count": footprints.len(), "pins": pins, "footprints": footprints}))
    });

cmd!(FOOTPRINT_SET, "sch.tools.footprint_manager.set", "Set Footprint", "Give components a footprint from the library: `footprint` is a library part id or a footprint name (library.search finds both; a name is refused, naming the parts, when footprints with different pads have it; `library`, as footprint.list gives it, says which is meant), for the parts named in `designators` (every unit of each). Parts already on a board take the new footprint there too. Refuses a footprint with different pad numbers from the pins of any selected component that has pins, naming them; a footprint with pads on a component with no pins is accepted and its pads are named in `warnings`. A part from a generic's \"later\" pinout is refused until its package and pinout are chosen with sch.component.set_package. A footprint other than the part's own marks the component Unverified.", edits: true,
    example: json!({"designators": ["R1"], "footprint": "RES-0603"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { designators: Vec<String>, footprint: String, library: Option<String> }
        let a: A = params("sch.tools.footprint_manager.set", v)?;
        let selected = selected_footprint_parts(s, &a.designators)?;
        if let Some((c, _)) = selected.iter().find(|(c, _)| super::choosefp::later_generic(c).is_some()) {
            return Err(Error::Refused(format!("{}: {}", super::choosefp::lacking(c, &c.designator), super::choosefp::choose_footprint(s, c))));
        }
        let want = a.footprint.trim();
        let from = match &a.library {
            Some(l) => Some(super::footprint::in_library(s, want, l)?),
            None => super::footprint::one(s, want)?.cloned(),
        };
        // The sheet keeps the name alone, which can mean another library's footprint.
        if let Some(p) = &from && s.footprint_source(&p.id).is_some_and(|q| q.footprint != p.footprint) {
            return Err(Error::Refused(format!("the project would take another footprint named {}, as more than one library has the name. Rename one of them first (footprint.rename {{\"footprint\": \"{}\", \"library\": its library, \"to\": a new name}})", p.footprint.name, p.footprint.name)));
        }
        let part = from.filter(|p| !p.symbol_only())
            .ok_or_else(|| Error::Refused(format!("no library has a footprint `{want}`; find one with library.search or make it with library.create_part")))?;
        let name = part.footprint.name.clone();
        if let Some((c, needed)) = selected.iter().find(|(_, needed)| !needed.is_empty() && !part.footprint.fits(needed)) {
            let (no_pad, no_pin) = super::choosefp::pairing(needed.iter().copied(), &part.footprint);
            let why = super::choosefp::mismatch_text(&no_pad, &no_pin).unwrap_or_default();
            return Err(Error::Refused(format!("{name} does not match the pin numbers of {}: {why}. Choose a footprint with the same numbers, or change the part's pins (part.open)", c.designator)));
        }
        let mut warnings = vec![];
        let no_pin: Vec<String> = part.footprint.pad_names().into_iter().map(str::to_string).collect();
        for (c, _) in selected.iter().filter(|(_, needed)| needed.is_empty()) {
            if let Some(w) = super::choosefp::mismatch_text(&[], &no_pin) {
                warnings.push(format!("{}: {w}", c.designator));
            }
        }
        let mut changed = vec![];
        for sh in &mut s.project.sheets {
            for it in &mut sh.items {
                if let sch::Kind::Component(c) = &mut it.kind && a.designators.contains(&c.designator) {
                    super::choosefp::record(c, &part, s.library.get(&c.lib_ref));
                    c.footprints.retain(|f| *f != name);
                    c.footprints.insert(0, name.clone());
                    if !changed.contains(&c.designator) { changed.push(c.designator.clone()) }
                }
            }
        }
        // Let the outer edit own the entire schematic and PCB transaction.
        let set_board_component = s.command("pcb.component.set").expect("registered PCB component command").run;
        let mut on_board = vec![];
        for bi in 0..s.project.boards.len() {
            for drawn in &changed {
                // A sheet used several times gives one board part for each channel.
                for d in coppercraft_connect::channels::names(&s.project, drawn) {
                    if !s.project.boards[bi].components.iter().any(|c| c.designator == d) {
                        continue;
                    }
                    set_board_component(s, json!({"board": bi, "designator": d, "footprint": part.id}))?;
                    let trust = s.project.sch_components().find(|(_, c)| c.designator == *drawn).and_then(|(_, c)| coppercraft_model::param(&c.params, "Verified").map(str::to_string));
                    if let Some(trust) = trust
                        && let Some(c) = s.project.boards[bi].components.iter_mut().find(|c| c.designator == d)
                    {
                        set_param(&mut c.params, "Verified", trust);
                    }
                    on_board.push(d);
                }
            }
        }
        super::variants::refresh_trust(s);
        let mut out = json!({"footprint": name, "from": part.id, "changed": changed, "on_board": on_board});
        if !warnings.is_empty() {
            out["warnings"] = json!(warnings);
        }
        Ok(out)
    });

cmd!(RULE_CHECK, "sch.tools.component_rule_check", "Component Rule Check", "Check every schematic component for what a build needs: no footprint, no footprint in any library, no MPN (a part number to order), and a library part nobody checked against its datasheet, or a footprint other than the one it was checked with (`unverified`). Each finding names the component and the fix. Nothing changes; `ok` is true when there are no findings.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("sch.tools.component_rule_check", v)?;
        let known: Vec<String> = s.library.parts.iter().chain(s.footprints.iter().map(|f| &f.part)).map(|p| p.footprint.name.to_lowercase()).collect();
        let mut findings: Vec<Value> = vec![];
        for (si, id, c) in comps(s) {
            let mut add = |rule: &str, msg: String, fix: &str| findings.push(json!({"rule": rule, "sheet": si, "id": id, "designator": c.designator, "message": msg, "fix": fix}));
            let fp = footprint_now(s, c);
            let part = s.library.get(&c.lib_ref);
            if !c.attrs.kind.on_board() {
                // It needs no footprint.
            } else if fp.is_empty() {
                add("missing_footprint", super::choosefp::lacking(c, &c.designator), &super::choosefp::choose_footprint(s, c));
            } else if !known.contains(&fp.to_lowercase()) {
                add("unknown_footprint", format!("{} uses footprint {fp}, which no library has", c.designator), "sch.tools.footprint_manager.set to a library footprint, or add the footprint to the project library");
            }
            let mpn = coppercraft_model::param(&c.params, "MPN").filter(|m| !m.is_empty()).or_else(|| part.map(|p| p.mpn.as_str()).filter(|m| !m.is_empty()));
            if mpn.is_none() {
                add("missing_mpn", format!("{} has no MPN", c.designator), "sch.component.set_param {designator, name: \"MPN\", value} with a number from the datasheet or distributor page");
            }
            if part.is_none_or(|p| p.trust() != coppercraft_parts::Trust::Verified) {
                add("unverified", format!("{} is part {}, which no one has verified against its datasheet", c.designator, c.lib_ref), "check its symbol and footprint against the datasheet, then library.verify");
            } else if super::choosefp::changed(s, c) {
                add("unverified", format!("{} does not have the footprint part {} was verified with: another one was chosen for it", c.designator, c.lib_ref), "check the chosen footprint against the datasheet, or give the part's own back with sch.tools.footprint_manager.set");
            }
        }
        let count = findings.len();
        Ok(json!({"ok": count == 0, "count": count, "findings": findings}))
    });

pub(super) use coppercraft_model::ORDER_FIELDS;

/// What library part `part` gives for order field `name`, empty when it has none.
pub(super) fn order_value<'a>(part: &'a coppercraft_parts::Part, name: &str) -> &'a str {
    let own = match name {
        "MPN" => part.mpn.as_str(),
        "Manufacturer" => part.manufacturer.as_str(),
        _ => "",
    };
    part.param(name).filter(|v| !v.is_empty()).unwrap_or(own)
}

/// Make the order fields the new part's: one it lacks is emptied, not removed, so that it
/// reaches a board that has the old part's number.
fn order_as(params: &mut Vec<coppercraft_model::Param>, part: &coppercraft_parts::Part) {
    for name in ORDER_FIELDS {
        let val = order_value(part, name);
        if !val.is_empty() || params.iter().any(|p| p.name.eq_ignore_ascii_case(name)) {
            set_param(params, name, val.to_string());
        }
    }
}

cmd!(SWAP_PARTS, "sch.tools.swap_parts", "Swap Parts", "Replace the library part of components with another that has the same pins: `designators` become library part `part` (same pin numbers, so the wires stay). Position, designator and unit stay; the symbol, description, footprint and part parameters follow the new part, and a board's footprint changes with it. The value and the order fields (MPN, Manufacturer, LCSC, Supplier and their part numbers) are the new part's on both; one the new part lacks is left empty. Refuses when the pin numbers differ and lists them.", edits: true,
    example: json!({"designators": ["R1"], "part": "RES-0805"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { designators: Vec<String>, part: String }
        let a: A = params("sch.tools.swap_parts", v)?;
        let part = s.library.get(&a.part).cloned().ok_or_else(|| Error::Refused(format!("no part `{}` in the library (try library.search)", a.part)))?;
        let source = s.part_source(&part.id);
        let mut swapped = vec![];
        let mut refuse = None;
        for sh in &mut s.project.sheets {
            for it in &mut sh.items {
                let sch::Kind::Component(c) = &mut it.kind else { continue };
                if !a.designators.contains(&c.designator) { continue }
                let symbol = part.unit(c.part.max(1));
                let nums = |sy: &sch::Symbol| { let mut n: Vec<String> = sy.pins.iter().map(|p| p.number.clone()).collect(); n.sort(); n.dedup(); n };
                let (old, new) = (nums(&c.symbol), nums(&symbol));
                if old != new {
                    refuse = Some(format!("{} has pins {} but {} has {}: pick a part with the same pin numbers", c.designator, old.join(","), part.id, new.join(",")));
                    break;
                }
                c.symbol = symbol;
                c.lib_ref = part.id.clone();
                c.attrs.library = source.as_str().into();
                c.description = part.description.clone();
                c.footprints = Some(part.footprint.name.clone()).filter(|f| !f.is_empty()).into_iter().collect();
                c.part_count = part.unit_count();
                if let Some(val) = part.param("Value").filter(|v| !v.is_empty()) {
                    set_param(&mut c.params, "Value", val.to_string());
                }
                order_as(&mut c.params, &part);
                set_param(&mut c.params, "Verified", part.trust().label().to_string());
                super::choosefp::forget(c);
                if !swapped.contains(&c.designator) { swapped.push(c.designator.clone()) }
            }
        }
        if let Some(m) = refuse { return Err(Error::Refused(m)) }
        if let Some(d) = a.designators.iter().find(|d| !swapped.contains(d)) {
            return Err(super::channels::no_component(&s.project, d, &format!("no component {d} in the schematic")));
        }
        for bi in 0..s.project.boards.len() {
            for d in swapped.iter().flat_map(|d| coppercraft_connect::channels::names(&s.project, d)).collect::<Vec<_>>() {
                if s.project.boards[bi].components.iter().any(|c| c.designator == d) {
                    s.run_within("pcb.component.set", json!({"board": bi, "designator": d, "footprint": part.id}))?;
                    for c in s.project.boards[bi].components.iter_mut().filter(|c| c.designator == d) {
                        if let Some(val) = part.param("Value").filter(|v| !v.is_empty()) {
                            set_param(&mut c.params, "Value", val.to_string());
                        }
                        order_as(&mut c.params, &part);
                    }
                }
            }
        }
        super::variants::refresh_trust(s);
        Ok(json!({"part": part.id, "swapped": swapped, "status": part.trust().label()}))
    });

/// Eight letters from a counter, in the style of Altium unique ids.
pub(super) fn unique_letters(mut n: u64) -> String {
    n = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5_5A5A;
    (0..8).map(|_| { let c = (b'A' + (n % 26) as u8) as char; n /= 26; c }).collect()
}

cmd!(RESET_UNIQUE_IDS, "sch.tools.reset_unique_identifiers", "Reset Unique Identifiers", "Give every schematic component a fresh unique id (the link between a schematic part and its board part). Board parts linked by the old id, or by designator, take the new one, so nothing comes unlinked. Use it after copying a project, so the copy does not share ids with the original. Parts of one multi-part component keep sharing one id.", edits: true,
    example: json!({}),
    run: |s, v| {
        no_params("sch.tools.reset_unique_identifiers", v)?;
        let mut by_designator: std::collections::BTreeMap<String, (String, String)> = Default::default();
        let mut count = 0;
        let ids: Vec<coppercraft_model::Id> = (0..s.project.sheets.iter().map(|sh| sh.items.len()).sum::<usize>()).map(|_| s.project.new_id()).collect();
        let mut next = ids.into_iter();
        for sh in &mut s.project.sheets {
            for it in &mut sh.items {
                let sch::Kind::Component(c) = &mut it.kind else { continue };
                let new = match by_designator.get(&c.designator) {
                    Some((_, n)) if !c.designator.ends_with('?') => n.clone(),
                    _ => unique_letters(next.next().map_or(0, |i| i.0)),
                };
                by_designator.entry(c.designator.clone()).or_insert((c.unique_id.clone(), new.clone()));
                c.unique_id = new;
                count += 1;
            }
        }
        for b in &mut s.project.boards {
            for c in &mut b.components {
                let hit = by_designator.values().find(|(old, _)| !old.is_empty() && *old == c.unique_id).map(|(_, n)| n.clone()).or_else(|| by_designator.get(&c.designator).map(|(_, n)| n.clone()));
                if let Some(n) = hit { c.unique_id = n }
            }
        }
        Ok(json!({"reset": count}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    fn two_resistors() -> Session {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Alpha"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 1, "part": "CAP-0603", "at": ["1000mil", "1000mil"], "designator": "C1"})).unwrap();
        s
    }

    #[test]
    fn rule_check_flags_a_verified_part_with_another_footprint() {
        let mut s = two_resistors();
        s.library.parts.iter_mut().find(|p| p.id == "RES-0603").unwrap().verified = Some(Default::default());
        let unverified = |s: &mut Session| s.run("sch.tools.component_rule_check", json!({})).unwrap()["findings"].as_array().unwrap().iter().any(|f| f["designator"] == "R1" && f["rule"] == "unverified");
        assert!(!unverified(&mut s));
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": "RES-0805"})).unwrap();
        assert!(unverified(&mut s), "another footprint than the one that was checked");
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": "RES-0603"})).unwrap();
        assert!(!unverified(&mut s));
    }

    #[test]
    fn find_component_selects_and_says_where() {
        let mut s = two_resistors();
        let r = s.run("sch.tools.find_component", json!({"query": "c*"})).unwrap();
        assert_eq!(r["count"], 1, "{r}");
        assert_eq!(r["matches"][0]["designator"], "C1");
        assert_eq!(r["focus"]["sheet"], 1);
        assert_eq!(s.selection.len(), 1);
        let c1 = r["matches"][0]["id"].as_u64().unwrap();
        let picked = vec![crate::Sel::Sheet { sheet: 1, id: c1 }];
        assert_eq!(s.selection, picked, "the C1 match is selected");
        assert_eq!(s.run("sch.tools.find_component", json!({"query": "res-0603", "select": false})).unwrap()["count"], 1);
        assert_eq!(s.selection, picked, "select: false leaves the selection alone");
        assert_eq!(s.run("sch.tools.find_component", json!({"query": "zzz"})).unwrap()["count"], 0);
        assert!(s.run("sch.tools.find_component", json!({"query": " "})).is_err());
    }

    #[test]
    fn sheets_get_numbers() {
        let mut s = two_resistors();
        let r = s.run("sch.tools.annotation.number_schematic_sheets", json!({"order": "name"})).unwrap();
        assert_eq!(r["total"], 2);
        fn n(s: &Session, i: usize, k: &str) -> String { coppercraft_model::param(&s.project.sheets[i].params, k).unwrap().to_string() }
        assert_eq!((n(&s, 1, "SheetNumber"), n(&s, 0, "SheetNumber"), n(&s, 0, "SheetTotal")), ("1".into(), "2".into(), "2".into()));
        s.run("sch.tools.annotation.number_schematic_sheets", json!({"start": 5})).unwrap();
        assert_eq!(n(&s, 0, "SheetNumber"), "5");
        assert_eq!(n(&s, 1, "SheetTotal"), "6");
        assert!(s.run("sch.tools.annotation.number_schematic_sheets", json!({"order": "x"})).is_err());
    }

    #[test]
    fn footprint_table_set_and_rule_check() {
        let mut s = two_resistors();
        let t = s.run("sch.tools.footprint_manager", json!({})).unwrap();
        assert_eq!(t["count"], 2);
        assert_eq!(t["missing"], 0);
        let fp = t["rows"][0]["footprint"].as_str().unwrap().to_string();
        assert!(!fp.is_empty());
        // The footprint of RES-0805 goes on R1.
        let wide = s.library.get("RES-0805").unwrap().footprint.name.clone();
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": wide})).unwrap();
        let t = s.run("sch.tools.footprint_manager", json!({})).unwrap();
        let r1 = t["rows"].as_array().unwrap().iter().find(|r| r["designator"] == "R1").unwrap();
        assert_eq!(r1["footprint"], wide.as_str());
        assert!(s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": "NOPE-9"})).is_err());
        assert!(s.run("sch.tools.footprint_manager.set", json!({"designators": ["R99"], "footprint": wide})).is_err());
        // Footprints that fit R1: two pads named 1 and 2, its current one first; a query narrows them.
        let c = s.run("sch.tools.footprint_manager.candidates", json!({"designators": ["R1"]})).unwrap();
        let list = c["footprints"].as_array().unwrap();
        assert_eq!(list[0]["footprint"], wide.as_str());
        assert_eq!(list[0]["current"], true);
        let soic = s.library.parts.iter().find(|p| p.pins().count() == 8).unwrap().footprint.name.clone();
        assert!(!list.iter().any(|f| f["footprint"] == soic.as_str()), "an eight-pad footprint is never offered for a resistor");
        assert!(list.iter().any(|f| f["footprint"] == s.library.get("RES-0603").unwrap().footprint.name.as_str()));
        let q = s.run("sch.tools.footprint_manager.candidates", json!({"designators": ["R1"], "query": "0603"})).unwrap();
        assert!(q["footprints"].as_array().is_some_and(|l| !l.is_empty() && l.iter().any(|f| f["footprint"] == s.library.get("RES-0603").unwrap().footprint.name.as_str())), "{q}");
        assert!(q["footprints"].as_array().unwrap().iter().all(|f| f["footprint"].as_str().unwrap().contains("0603") || s.library.get(f["part"].as_str().unwrap()).unwrap().matches("0603")));
        assert!(s.run("sch.tools.footprint_manager.candidates", json!({"designators": ["R99"]})).is_err());
        // Rule check: clear one footprint and the MPN of C1.
        for it in &mut s.project.sheets[1].items {
            if let coppercraft_model::sch::Kind::Component(c) = &mut it.kind {
                // Its library part would give it one, so it is a part of no library.
                c.footprints.clear();
                c.lib_ref = "GONE".into();
                c.params.retain(|p| !p.name.eq_ignore_ascii_case("MPN"));
            }
        }
        let r = s.run("sch.tools.component_rule_check", json!({})).unwrap();
        let rules: Vec<String> = r["findings"].as_array().unwrap().iter().filter(|f| f["designator"] == "C1").map(|f| f["rule"].as_str().unwrap().to_string()).collect();
        assert!(rules.contains(&"missing_footprint".to_string()), "{r}");
        assert!(rules.contains(&"unverified".to_string()), "starter parts are unverified: {r}");
        assert_eq!(r["ok"], false);
    }

    #[test]
    fn mixed_pin_counts_offer_no_footprint_and_refuse_application() {
        let mut s = two_resistors();
        let part = s.library.get("SOIC-8").unwrap();
        let footprint = part.footprint.name.clone();
        s.run("sch.place.part", json!({"sheet": 0, "part": "SOIC-8", "at": [0, 0], "designator": "J1"})).unwrap();
        let before = serde_json::to_value(&s.project).unwrap();
        let choices = s.run("sch.tools.footprint_manager.candidates", json!({"designators": ["R1", "J1"]})).unwrap();
        assert_eq!(choices["count"], 0);
        assert!(s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1", "J1"], "footprint": footprint})).is_err());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
    }

    #[test]
    fn footprint_compatibility_uses_placed_pins_when_the_library_changes() {
        let mut s = two_resistors();
        let mut library_part = s.library.get("RES-0603").unwrap().clone();
        library_part.symbol.pins[1].number = "3".into();
        s.library.add([library_part]);
        assert_eq!(s.library.get("RES-0603").unwrap().symbol.pins[1].number, "3");

        let wide = s.library.get("RES-0805").unwrap().footprint.name.clone();
        let choices = s.run("sch.tools.footprint_manager.candidates", json!({"designators": ["R1"]})).unwrap();
        assert!(choices["footprints"].as_array().unwrap().iter().any(|choice| choice["footprint"] == wide.as_str()));
        assert!(s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": wide})).is_ok());
    }

    #[test]
    fn changing_footprints_undoes_and_redoes_as_one_edit() {
        let mut s = two_resistors();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let before_eco = serde_json::to_value(&s.project).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let before_manager = serde_json::to_value(&s.project).unwrap();
        let wide = s.library.get("RES-0805").unwrap().footprint.name.clone();
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1", "C1"], "footprint": wide})).unwrap();
        assert!(s.project.boards[0].components.iter().all(|c| c.footprint.name == wide));
        let after_manager = serde_json::to_value(&s.project).unwrap();

        assert!(s.undo().is_some());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before_manager);
        assert!(s.undo().is_some());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before_eco);
        assert!(s.redo().is_some());
        assert!(s.redo().is_some());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), after_manager);
    }

    #[test]
    fn swap_parts_keeps_the_place_and_checks_the_pins() {
        let mut s = two_resistors();
        s.run("sch.tools.swap_parts", json!({"designators": ["R1"], "part": "RES-0805"})).unwrap();
        let c = s.project.sch_components().map(|(_, c)| c).find(|c| c.designator == "R1").unwrap();
        assert_eq!(c.lib_ref, "RES-0805");
        assert_eq!(c.footprints[0], s.library.get("RES-0805").unwrap().footprint.name);
        let err = s.run("sch.tools.swap_parts", json!({"designators": ["R1"], "part": "SOIC-8"})).unwrap_err().to_string();
        assert!(err.contains("same pin numbers"), "{err}");
        assert!(s.run("sch.tools.swap_parts", json!({"designators": ["R1"], "part": "NOPE"})).is_err());
        assert!(s.run("sch.tools.swap_parts", json!({"designators": ["R9"], "part": "RES-0805"})).is_err());
    }

    #[test]
    fn swap_parts_puts_that_parts_pads_on_the_board() {
        let mut s = two_resistors();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        // Two parts name their footprint the same but have different pads; the other loads later.
        let small = coppercraft_parts::Part { id: "SAME-SMALL".into(), ..s.library.get("RES-0603").unwrap().clone() };
        let mut other = coppercraft_parts::Part { id: "SAME-WIDE".into(), footprint: s.library.get("RES-0805").unwrap().footprint.clone(), ..small.clone() };
        other.footprint.name = small.footprint.name.clone();
        let sizes = |f: &coppercraft_model::pcb::Footprint| f.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.size)) } else { None }).collect::<Vec<_>>();
        let (want, wrong) = (sizes(&small.footprint), sizes(&other.footprint));
        assert_ne!(want, wrong);
        s.library.add([small, other]);
        for (part, pads) in [("SAME-SMALL", &want), ("SAME-WIDE", &wrong)] {
            s.run("sch.tools.swap_parts", json!({"designators": ["R1"], "part": part})).unwrap();
            let on_board = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap();
            assert_eq!(&sizes(&on_board.footprint), pads, "{part}");
        }
    }

    #[test]
    fn update_pcb_names_the_chosen_footprints_part_in_its_fix() {
        let mut s = two_resistors();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": "RES-0805"})).unwrap();
        s.run("pcb.component.set", json!({"designator": "R1", "footprint": "RES-0402"})).unwrap();
        let r = s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        // The sheet has the 0805 footprint chosen for it, so that is what the fix must put on.
        assert!(r.to_string().contains(r#"\"footprint\": \"RES-0805\""#), "{r}");
    }

    #[test]
    fn reset_unique_ids_keeps_the_board_linked() {
        let mut s = two_resistors();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let before: Vec<String> = s.project.sch_components().map(|(_, c)| c.unique_id.clone()).collect();
        s.run("sch.tools.reset_unique_identifiers", json!({})).unwrap();
        let after: Vec<(String, String)> = s.project.sch_components().map(|(_, c)| (c.designator.clone(), c.unique_id.clone())).collect();
        assert!(after.iter().all(|(_, u)| u.len() == 8 && u.chars().all(|c| c.is_ascii_uppercase())), "{after:?}");
        assert!(after.iter().zip(&before).all(|((_, a), b)| a != b));
        assert_ne!(after[0].1, after[1].1);
        for (d, u) in &after {
            let bc = s.project.boards[0].components.iter().find(|c| c.designator == *d).unwrap();
            assert_eq!(&bc.unique_id, u, "{d} stays linked");
        }
    }
}
