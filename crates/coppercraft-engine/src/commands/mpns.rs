//! Finding and filling in orderable part numbers (MPNs) on placed schematic parts.

use super::replace::Names;
use super::sheets::set_param;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::order::{ORDER_FIELDS, order_value, set_order};
use coppercraft_model::{param, sch};
use coppercraft_parts::{Part, mpn};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn all() -> Vec<&'static Command> {
    vec![&LIB_MPNS, &SCH_COMPONENT_SET_MPN, &SCH_COMPONENT_FILL_MPNS]
}

/// The MPN and what goes with it that the built-in table gives a part.
pub(super) struct Auto {
    pub(super) manufacturer: String,
    pub(super) mpn: String,
    pub(super) lcsc: Option<String>,
}

pub(super) fn auto_of(id: &str, value: &str) -> Option<Auto> {
    mpn::mpn_for(id, value).map(Auto::from)
}

impl From<(&str, String)> for Auto {
    fn from((manufacturer, mpn): (&str, String)) -> Auto {
        let lcsc = coppercraft_parts::lcsc::lcsc_for(&mpn).map(str::to_string);
        Auto { manufacturer: manufacturer.to_string(), mpn, lcsc }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum OrderKind {
    Mpn,
    Manufacturer,
    Lcsc,
    Other,
}

pub(super) fn order_kind(name: &str) -> Option<OrderKind> {
    let n = name.to_lowercase();
    if n.contains("datasheet") || n.contains("componentlink") {
        return None;
    }
    match coppercraft_model::order::order_field(name) {
        Some(("MPN", _)) => Some(OrderKind::Mpn),
        Some(("Manufacturer", _)) => Some(OrderKind::Manufacturer),
        Some(("LCSC", _)) => Some(OrderKind::Lcsc),
        Some(_) => Some(OrderKind::Other),
        None => super::replace::order_like(name).then_some(OrderKind::Other),
    }
}

fn component_value(c: &sch::Component) -> String {
    param(&c.params, "Value").map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).or_else(|| coppercraft_model::params::comment(c)).unwrap_or_default()
}

/// The library part of `c` as it stands on the sheet: its own symbol, footprint and parameters.
fn placed_part(s: &Session, c: &sch::Component) -> Part {
    let mut p = s.library.get(&c.lib_ref).cloned().unwrap_or_else(|| Part {
        id: c.lib_ref.clone(),
        prefix: c.designator.chars().take_while(char::is_ascii_alphabetic).collect(),
        ..Default::default()
    });
    p.symbol = c.symbol.clone();
    if let Some(name) = c.footprints.iter().map(|f| f.trim()).find(|f| !f.is_empty()) {
        p.footprint.name = name.to_string();
    }
    p.params = c.params.clone();
    p
}

fn suggestion_json(x: &mpn::Suggestion) -> Value {
    let mut o = json!({"mpn": x.mpn, "manufacturer": x.manufacturer, "description": x.description, "trust": x.trust.label()});
    if let Some(lcsc) = x.lcsc.as_deref().filter(|l| !l.is_empty()) {
        o["lcsc"] = json!(lcsc);
    }
    if let Some(part) = &x.part {
        o["part"] = json!(part);
    }
    if let Some(better) = &x.better {
        o["better"] = json!(better);
    }
    o
}

fn no_mpn_note(designator: Option<&str>) -> String {
    let what = designator.map_or("this part".to_string(), |d| d.to_string());
    format!("no MPN is known for {what}: type the number from the distributor with sch.component.set_mpn (or sch.set_param with name MPN), then check it fits the footprint")
}

cmd!(LIB_MPNS, "library.mpns", "Suggested MPNs", "List the MPNs that fit a placed part or a library part with a value, as `mpns` with each `{mpn, manufacturer, lcsc?, description, part?, trust, better?}`. Name a placed part by `sheet` and `id`, or by `designator`; or give a library `part` and its `value`. The number from the part's own table comes first, then library parts of the same kind, package, value and pinout with the ratings the part states, and last those with a higher voltage or power or a tighter tolerance: `better` says what differs. The placed part's existing number is `current` when it has one, and `note` says how to enter one when none is known. Nothing is changed.", edits: false, effect: Reads,
    example: json!({"designator": "R1"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            sheet: Option<usize>,
            id: Option<u64>,
            designator: Option<String>,
            part: Option<String>,
            value: Option<String>,
        }
        let a: A = params("library.mpns", v)?;
        let (got, current, designator) = if let Some(part) = a.part.as_deref() {
            let id = part.trim();
            if id.is_empty() {
                return Err(Error::Refused("`part` is empty; give a library part id such as \"RES-0603\", or name a placed part with `sheet` and `id` or `designator`".into()));
            }
            let p = s.library.get(id).cloned().ok_or_else(|| Error::Refused(format!("no part `{id}` in the library (try library.search)")))?;
            let value = a.value.unwrap_or_default();
            (mpn::suggest(&s.library, &p, &value), None, None)
        } else {
            let (si, ii) = super::comp_params::find(s, a.sheet, a.id, a.designator.as_deref())?;
            let c = match &s.project.sheets[si].items[ii].kind {
                sch::Kind::Component(c) => c,
                _ => unreachable!("find returned a component"),
            };
            let p = placed_part(s, c);
            let value = component_value(c);
            let current = order_value(&c.params, "MPN").map(str::to_string);
            (mpn::suggest(&s.library, &p, &value), current, Some(c.designator.clone()))
        };
        let mpns: Vec<Value> = got.iter().map(suggestion_json).collect();
        let mut out = json!({"mpns": mpns});
        if let Some(c) = current.filter(|c| !c.trim().is_empty()) {
            out["current"] = json!(c);
        }
        if mpns.is_empty() {
            out["note"] = json!(no_mpn_note(designator.as_deref()));
        }
        Ok(out)
    });

/// The schematic items `names` designates, all units of a numbered part once.
fn matching(s: &Session, names: &[String]) -> Result<Vec<(usize, u64)>> {
    let mut out = vec![];
    let mut seen = BTreeSet::new();
    for raw in names {
        let name = raw.trim();
        if name.is_empty() {
            return Err(Error::Refused("a designator cannot be empty; give each part as \"R1\"".into()));
        }
        let drawn = super::channels::drawn(&s.project, name);
        let found: Vec<(usize, u64)> = super::replace::components(s)
            .filter(|(_, _, c)| c.designator.eq_ignore_ascii_case(&drawn) || sch::part_designator(c).eq_ignore_ascii_case(name))
            .map(|(si, id, _)| (si, id))
            .collect();
        if found.is_empty() {
            return Err(super::channels::no_component(&s.project, name, &format!("no component {name} in the schematic (check the designator, or annotate first)")));
        }
        for item in found {
            if seen.insert(item) {
                out.push(item);
            }
        }
    }
    Ok(out)
}

cmd!(SCH_COMPONENT_SET_MPN, "sch.component.set_mpn", "Set MPN", "Set the MPN (manufacturer part number) on the placed schematic parts named by `designators`, by `sheet` and `ids`, or by `items` on any sheets; every unit of a part gets it. `manufacturer` and `lcsc` are set when given. A part that had another MPN loses the order fields that went with it and are not given (Manufacturer, LCSC, Supplier, Supplier PN), so nobody orders the old part: `cleared` names them. `clear` true, in place of `mpn`, takes the MPN and those fields away. Nothing else changes: the symbol, footprint, value and designator stay as they are, even when the MPN belongs to a library part with another footprint. Use library.mpns to see numbers that fit a part.", edits: true,
    example: json!({"designators": ["R1"], "mpn": "RC0603FR-0710KL", "manufacturer": "Yageo", "lcsc": "C98220"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct At { sheet: usize, id: u64 }
        #[derive(Deserialize)]
        struct A {
            #[serde(default, alias = "designator")]
            designators: Option<Names>,
            sheet: Option<usize>,
            #[serde(default)]
            ids: Vec<u64>,
            #[serde(default)]
            items: Vec<At>,
            #[serde(default)]
            mpn: String,
            manufacturer: Option<String>,
            lcsc: Option<String>,
            #[serde(default)]
            clear: bool,
        }
        let a: A = params("sch.component.set_mpn", v)?;
        let names = match a.designators { Some(Names::One(n)) => vec![n], Some(Names::Many(n)) => n, None => vec![] };
        let value = a.mpn.trim();
        if a.clear && (!value.is_empty() || a.manufacturer.is_some() || a.lcsc.is_some()) {
            return Err(Error::Refused("`clear` takes the MPN away: give it without `mpn`, `manufacturer` and `lcsc`".into()));
        }
        if !a.clear && value.is_empty() {
            return Err(Error::Refused("`mpn` is empty; give the manufacturer part number to set, or `clear`: true to take the MPN away".into()));
        }
        let given = [("Manufacturer", &a.manufacturer), ("LCSC", &a.lcsc)];
        let (mut changed, mut cleared) = (vec![], BTreeSet::new());
        let mut targets = if a.items.is_empty() || !names.is_empty() || !a.ids.is_empty() { super::replace::targets(s, &names, a.sheet, &a.ids)? } else { vec![] };
        for at in &a.items {
            for t in super::replace::targets(s, &[], Some(at.sheet), &[at.id])? {
                if !targets.iter().any(|known| known.units == t.units) { targets.push(t) }
            }
        }
        for t in targets {
            for (si, id, _) in t.units {
                let Some(item) = s.project.sheets.get_mut(si).and_then(|sh| sh.items.iter_mut().find(|it| it.id.0 == id)) else { continue };
                let sch::Kind::Component(c) = &mut item.kind else { continue };
                if a.clear || order_value(&c.params, "MPN").is_some_and(|old| !old.eq_ignore_ascii_case(value)) {
                    for field in ORDER_FIELDS.into_iter().filter(|f| *f != "MPN") {
                        if order_value(&c.params, field).is_some() {
                            set_order(&mut c.params, field, "");
                            if !given.iter().any(|(f, v)| *f == field && v.is_some()) {
                                cleared.insert(field);
                            }
                        }
                    }
                }
                set_order(&mut c.params, "MPN", value);
                for (field, text) in given {
                    if let Some(text) = text {
                        set_order(&mut c.params, field, text.trim());
                    }
                }
            }
            changed.push(t.designator);
        }
        let mut out = json!({"designators": changed, "mpn": value});
        if !cleared.is_empty() {
            out["cleared"] = json!(cleared);
        }
        Ok(out)
    });

/// The number to fill in for a placed part, given all its units, or why it is left as it is.
fn number_for(units: &[&sch::Component], part: &Part, value: &str) -> std::result::Result<Auto, &'static str> {
    if units.iter().any(|c| order_value(&c.params, "MPN").is_some()) {
        return Err("an MPN is already set");
    }
    if units.iter().any(|c| coppercraft_outjob::is_dnp(&c.params)) {
        return Err("marked do not fit (DNP)");
    }
    if units.iter().any(|c| !c.attrs.kind.in_bom()) {
        return Err("the Type says not in the BOM");
    }
    mpn::decided(part, value).map(Auto::from)
}

cmd!(SCH_COMPONENT_FILL_MPNS, "sch.component.fill_mpns", "Fill in MPNs", "Fill in the MPN, manufacturer and LCSC number for every placed schematic part named by `designators` (default every part) that has none, as one undo step. Only parts whose value and package decide the part are filled: resistors, capacitors, LEDs, fixed regulators, crystals, pin headers and the like. A transistor is filled only when its value names the part (2N7002 gives 2N7002LT1G), never from its kind or pinout, and a part whose footprint or pinout was changed is not given the number of the old one, and a Tolerance, Voltage, Dielectric, Power or Load the part states must be that of the MPN. An MPN already there is never changed, and parts marked do not fit (DNP) or not in the BOM are left alone. Returns `filled` as `{designator, value, package, mpn, manufacturer, lcsc?, ratings?}` (`ratings` is what the MPN has, such as its voltage: check it where the part states none) and `left` grouped as `{designators, why}`; `preview` true gives the same answer and changes nothing.", edits: true,
    example: json!({"designators": ["R1"], "preview": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            #[serde(default)]
            designators: Option<Names>,
            #[serde(default)]
            preview: bool,
        }
        let a: A = params("sch.component.fill_mpns", v)?;
        let names: Option<Vec<String>> = a.designators.map(|n| match n {
            Names::One(d) => vec![d],
            Names::Many(ds) => ds,
        });
        let items = match &names {
            Some(names) => {
                if names.is_empty() {
                    return Err(Error::Refused("`designators` is empty; list the parts to fill, or leave it out for every part".into()));
                }
                matching(s, names)?
            }
            None => super::replace::components(s).map(|(si, id, _)| (si, id)).collect(),
        };
        // A key, the designator and the units of each part.
        type Group = (String, String, Vec<(usize, u64)>);
        let mut groups: Vec<Group> = vec![];
        for (si, id) in items {
            let Some(item) = s.project.sheets.get(si).and_then(|sh| sh.items.iter().find(|it| it.id.0 == id)) else { continue };
            let sch::Kind::Component(c) = &item.kind else { continue };
            let key = if c.designator.ends_with('?') { format!("{}#{}:{}", c.designator, si, id) } else { c.designator.clone() };
            match groups.iter_mut().find(|(k, _, _)| *k == key) {
                Some((_, _, list)) => list.push((si, id)),
                None => groups.push((key, c.designator.clone(), vec![(si, id)])),
            }
        }
        groups.sort_by_cached_key(|(_, d, list)| (coppercraft_model::designator_key(d), list[0].0, list[0].1));
        let (mut filled, mut left): (Vec<Value>, Vec<(String, String)>) = (vec![], vec![]);
        for (_, _, list) in groups {
            let units: Vec<&sch::Component> = super::replace::components(s).filter(|(si, id, _)| list.contains(&(*si, *id))).map(|(.., c)| c).collect();
            let Some(&first) = units.first() else { continue };
            let (designator, value, part) = (first.designator.clone(), component_value(first), placed_part(s, first));
            let (package, auto) = match number_for(&units, &part, &value) {
                Ok(auto) => (mpn::package_name(&part.footprint.name), auto),
                Err(why) => {
                    left.push((designator, why.into()));
                    continue;
                }
            };
            if !a.preview {
                for &(si, id) in &list {
                    let Some(item) = s.project.sheets.get_mut(si).and_then(|sh| sh.items.iter_mut().find(|it| it.id.0 == id)) else { continue };
                    let sch::Kind::Component(c) = &mut item.kind else { continue };
                    set_param(&mut c.params, "MPN", auto.mpn.clone());
                    set_param(&mut c.params, "Manufacturer", auto.manufacturer.clone());
                    if let Some(lcsc) = auto.lcsc.as_deref().filter(|l| !l.is_empty()) {
                        set_param(&mut c.params, "LCSC", lcsc.to_string());
                    }
                }
            }
            let mut entry = json!({"designator": designator, "value": value.trim(), "package": package, "mpn": auto.mpn.clone(), "manufacturer": auto.manufacturer.clone()});
            if let Some(lcsc) = auto.lcsc.as_deref().filter(|l| !l.is_empty()) {
                entry["lcsc"] = json!(lcsc);
            }
            let ratings = mpn::ratings_of(&auto.mpn);
            if !ratings.is_empty() {
                entry["ratings"] = json!(ratings);
            }
            filled.push(entry);
        }
        let mut grouped: Vec<(String, Vec<String>)> = vec![];
        for (designator, why) in left {
            match grouped.iter_mut().find(|(w, _)| *w == why) {
                Some((_, ds)) => ds.push(designator),
                None => grouped.push((why, vec![designator])),
            }
        }
        let left: Vec<Value> = grouped.into_iter().map(|(why, designators)| json!({"designators": designators, "why": why})).collect();
        Ok(json!({"filled": filled, "left": left}))
    });
