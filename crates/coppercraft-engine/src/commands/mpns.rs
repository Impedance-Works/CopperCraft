//! Finding and filling in orderable part numbers (MPNs) on placed schematic parts.

use super::replace::Names;
use super::sheets::set_param;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::{Param, param, sch};
use coppercraft_parts::{Part, generics, mpn};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn all() -> Vec<&'static Command> {
    vec![&LIB_MPNS, &SCH_COMPONENT_SET_MPN, &SCH_COMPONENT_FILL_MPNS]
}

/// The MPN and what goes with it that `mpn_for` gives a part with this value.
pub(super) struct Auto {
    pub(super) manufacturer: String,
    pub(super) mpn: String,
    pub(super) lcsc: Option<String>,
}

pub(super) fn auto_of(id: &str, value: &str) -> Option<Auto> {
    let (manufacturer, mpn) = mpn::mpn_for(id, value)?;
    let lcsc = coppercraft_parts::lcsc::lcsc_for(&mpn).map(str::to_string);
    Some(Auto { manufacturer: manufacturer.to_string(), mpn, lcsc })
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

fn order_value(params: &[Param], kind: OrderKind) -> Option<String> {
    let name = match kind {
        OrderKind::Mpn => "MPN",
        OrderKind::Manufacturer => "Manufacturer",
        OrderKind::Lcsc => "LCSC",
        OrderKind::Other => return None,
    };
    if let Some(v) = param(params, name).map(str::trim).filter(|v| !v.is_empty()) {
        return Some(v.to_string());
    }
    params.iter().find(|p| !p.name.starts_with('_') && !p.value.trim().is_empty() && order_kind(&p.name) == Some(kind)).map(|p| p.value.trim().to_string())
}

fn component_value(c: &sch::Component) -> String {
    param(&c.params, "Value").map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).or_else(|| coppercraft_model::params::comment(c)).unwrap_or_default()
}

fn placed_part(s: &Session, c: &sch::Component) -> Part {
    let mut p = match s.library.get(&c.lib_ref) {
        Some(p) => p.clone(),
        None => Part { id: c.lib_ref.clone(), ..Default::default() },
    };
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
    o
}

fn no_mpn_note(designator: Option<&str>) -> String {
    let what = designator.map_or("this part".to_string(), |d| d.to_string());
    format!("no MPN is known for {what}: type the number from the distributor with sch.component.set_mpn (or sch.set_param with name MPN), then check it fits the footprint")
}

cmd!(LIB_MPNS, "library.mpns", "Suggested MPNs", "List the MPNs that fit a placed part or a library part with a value, as `mpns` with each `{mpn, manufacturer, lcsc?, description, part?, trust}`. Name a placed part by `sheet` and `id`, or by `designator`; or give a library `part` and its `value`. The number from the part's own table comes first, then library parts of the same kind, package, value and pinout. The placed part's existing number is `current` when it has one, and `note` says how to enter one when none is known. Nothing is changed.", edits: false, effect: Reads,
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
            let current = order_value(&c.params, OrderKind::Mpn);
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

cmd!(SCH_COMPONENT_SET_MPN, "sch.component.set_mpn", "Set MPN", "Set the MPN (manufacturer part number) on the placed schematic parts named by `designators`. `mpn` is required; `manufacturer` and `lcsc` are set when given. Only the order fields MPN, Manufacturer and LCSC change: the symbol, footprint, value and designator stay as they are, even when the MPN belongs to a library part with another footprint. Use library.mpns to see numbers that fit a part.", edits: true,
    example: json!({"designators": ["R1"], "mpn": "RC0603FR-0710KL", "manufacturer": "Yageo", "lcsc": "C98220"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            designators: Names,
            mpn: String,
            #[serde(default)]
            manufacturer: Option<String>,
            #[serde(default)]
            lcsc: Option<String>,
        }
        let a: A = params("sch.component.set_mpn", v)?;
        let names: Vec<String> = match a.designators {
            Names::One(n) => vec![n],
            Names::Many(n) => n,
        };
        if names.is_empty() {
            return Err(Error::Refused("`designators` is empty; list the parts to give this MPN, such as [\"R1\"]".into()));
        }
        let value = a.mpn.trim();
        if value.is_empty() {
            return Err(Error::Refused("`mpn` is empty; give the manufacturer part number to set".into()));
        }
        let list = matching(s, &names)?;
        let mut changed = vec![];
        for (si, id) in list {
            let Some(item) = s.project.sheets.get_mut(si).and_then(|sh| sh.items.iter_mut().find(|it| it.id.0 == id)) else { continue };
            let sch::Kind::Component(c) = &mut item.kind else { continue };
            set_param(&mut c.params, "MPN", value.to_string());
            if let Some(m) = &a.manufacturer {
                set_param(&mut c.params, "Manufacturer", m.trim().to_string());
            }
            if let Some(l) = &a.lcsc {
                set_param(&mut c.params, "LCSC", l.trim().to_string());
            }
            changed.push(c.designator.clone());
        }
        Ok(json!({"designators": changed, "mpn": value}))
    });

fn is_led(p: &Part) -> bool {
    let fp = p.footprint.name.to_ascii_uppercase();
    generics::of_part(&p.id).is_some_and(|(g, _)| g.kind == "LEDs")
        || p.id.to_ascii_uppercase().starts_with("LED")
        || fp.starts_with("LED_")
        || fp.starts_with("CHIP_LED_")
}

fn is_transistor_or_diode(p: &Part) -> bool {
    let kind = generics::of_part(&p.id).map(|(g, _)| g.kind.as_str());
    if matches!(kind, Some("Transistors" | "Diodes")) {
        return true;
    }
    if kind == Some("LEDs") {
        return false;
    }
    !is_led(p) && matches!(p.category(), "Transistor" | "Diode")
}

fn value_is_base(value: &str, number: &str, part: &Part) -> bool {
    let v = value.trim();
    if v.is_empty() || v.eq_ignore_ascii_case(&part.id) {
        return false;
    }
    if generics::of_part(&part.id).is_some_and(|(g, _)| g.name.eq_ignore_ascii_case(v)) {
        return false;
    }
    if generics::transistor_kind(part).is_some_and(|k| k.eq_ignore_ascii_case(v)) {
        return false;
    }
    number.trim().to_ascii_lowercase().starts_with(&v.to_ascii_lowercase())
}

cmd!(SCH_COMPONENT_FILL_MPNS, "sch.component.fill_mpns", "Fill in MPNs", "Fill in the MPN, manufacturer and LCSC number for every placed schematic part named by `designators` (default every part) that has none, as one undo step. Only parts whose value and package decide the part are filled: resistors, capacitors, LEDs, fixed regulators, crystals, pin headers and the like. A transistor or diode is filled only when its value is the base of the known MPN (value 2N7002 gives 2N7002LT1G), never when its value is only its kind or its library id. An MPN already there is never changed, and parts marked do not fit (DNP) or not in the BOM are left alone. Returns `filled` as `{designator, value, package, mpn, manufacturer, lcsc?}` and `left` grouped as `{designators, why}`; `preview` true gives the same answer and changes nothing.", edits: true,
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
        let mut groups: Vec<(String, String, Vec<(usize, u64)>)> = vec![];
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
            let Some(first) = s.project.sheets.get(list[0].0).and_then(|sh| sh.items.iter().find(|it| it.id.0 == list[0].1)) else { continue };
            let sch::Kind::Component(c) = &first.kind else { continue };
            let c = c.clone();
            let designator = c.designator.clone();
            let value = component_value(&c);
            let part = placed_part(s, &c);
            if order_value(&c.params, OrderKind::Mpn).is_some() {
                left.push((designator, "it already has an MPN".into()));
                continue;
            }
            if coppercraft_outjob::is_dnp(&c.params) {
                left.push((designator, "marked do not fit (DNP)".into()));
                continue;
            }
            if !c.attrs.kind.in_bom() {
                left.push((designator, "its Type keeps it out of the BOM".into()));
                continue;
            }
            let Some(package) = mpn::package_of(&part) else {
                left.push((designator, "its package cannot be read".into()));
                continue;
            };
            if value.trim().is_empty() {
                left.push((designator, "it has no value to go by".into()));
                continue;
            }
            let Some(auto) = auto_of(&part.id, &value) else {
                left.push((designator, "no known MPN for its value and package".into()));
                continue;
            };
            if is_transistor_or_diode(&part) && !value_is_base(&value, &auto.mpn, &part) {
                left.push((designator, "its value does not name the part to order; give its MPN from the distributor".into()));
                continue;
            }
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
