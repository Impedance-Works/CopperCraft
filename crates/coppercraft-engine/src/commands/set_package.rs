//! Change Package: move a placed generic part to another of its packages or pinouts, keeping its
//! connections by pin name, its value and the parameters the user added.

use super::replace::{self, Names, Target, components, order_like, STANDARD};
use super::replace_keep::PinMap;
use super::sheets::set_param;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::{Param, param, sch};
use coppercraft_parts::Part;
use coppercraft_parts::generics::{self, Choice, Generic};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

pub fn all() -> Vec<&'static Command> {
    vec![&SET_PACKAGE]
}

/// The MPN and what goes with it that `mpn_for` gives a part with this value.
struct Auto {
    manufacturer: String,
    mpn: String,
    lcsc: Option<String>,
}

fn auto_of(id: &str, value: &str) -> Option<Auto> {
    let (manufacturer, mpn) = coppercraft_parts::mpn::mpn_for(id, value)?;
    let lcsc = coppercraft_parts::lcsc::lcsc_for(&mpn).map(str::to_string);
    Some(Auto { manufacturer: manufacturer.to_string(), mpn, lcsc })
}

#[derive(Clone, Copy, PartialEq)]
enum OrderKind {
    Mpn,
    Manufacturer,
    Lcsc,
    Other,
}

fn order_kind(name: &str) -> Option<OrderKind> {
    let n = name.to_lowercase();
    if n.contains("datasheet") || n.contains("componentlink") {
        return None;
    }
    match coppercraft_model::order::order_field(name) {
        Some(("MPN", _)) => Some(OrderKind::Mpn),
        Some(("Manufacturer", _)) => Some(OrderKind::Manufacturer),
        Some(("LCSC", _)) => Some(OrderKind::Lcsc),
        Some(_) => Some(OrderKind::Other),
        None => order_like(name).then_some(OrderKind::Other),
    }
}

fn auto_value(a: Option<&Auto>, kind: OrderKind) -> String {
    let Some(a) = a else { return String::new() };
    match kind {
        OrderKind::Mpn => a.mpn.clone(),
        OrderKind::Manufacturer => a.manufacturer.clone(),
        OrderKind::Lcsc => a.lcsc.clone().unwrap_or_default(),
        OrderKind::Other => String::new(),
    }
}

fn auto_matches(kind: OrderKind, value: &str, a: &Auto) -> bool {
    match kind {
        OrderKind::Mpn => value == a.mpn,
        OrderKind::Manufacturer => value == a.manufacturer,
        OrderKind::Lcsc => a.lcsc.as_deref() == Some(value),
        OrderKind::Other => false,
    }
}

/// Whether the old part's MPN came from `mpn_for` for its value.
fn has_auto(old: &[Param], old_id: &str, value: &str) -> bool {
    let Some(a) = auto_of(old_id, value) else { return false };
    old.iter().any(|p| !p.name.starts_with('_') && order_kind(&p.name) == Some(OrderKind::Mpn) && p.value == a.mpn)
}

/// Each manufacturer parameter of `old`: its name, old value and new value (empty when taken out).
fn order_changes(old: &[Param], old_id: &str, value: &str, new_id: &str) -> Vec<(String, String, String)> {
    let old_auto = auto_of(old_id, value);
    let new_auto = auto_of(new_id, value);
    old.iter().filter(|p| !p.name.starts_with('_')).filter_map(|p| {
        let kind = order_kind(&p.name)?;
        let new = match &old_auto {
            Some(a) if auto_matches(kind, &p.value, a) => auto_value(new_auto.as_ref(), kind),
            _ => String::new(),
        };
        Some((p.name.clone(), p.value.clone(), new))
    }).collect()
}

fn has(params: &[Param], name: &str) -> bool {
    params.iter().any(|p| p.name.eq_ignore_ascii_case(name))
}

/// Give the new part the MPNs the old package's value calls for, take out the rest, and
/// keep every parameter that was the user's own. `old_lib` are the old library part's parameters.
fn adjust_params(params: &mut Vec<Param>, u: &OldUnit, new_id: &str, d: &str, warnings: &mut Vec<String>) {
    let (old, old_id, value, old_lib, pkg) = (&u.params, &u.lib_ref, &u.value, u.lib_params.as_deref(), &u.package);
    for (name, was, now) in order_changes(old, old_id, value, new_id) {
        if was == now {
            continue;
        }
        if !was.is_empty() {
            let end = if now.is_empty() { "it was taken out".to_string() } else { format!("it is now {now}") };
            let w = format!("{d}: {name} {was} was for the {pkg} package, so {end}");
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        if now.is_empty() {
            params.retain(|p| !p.name.eq_ignore_ascii_case(&name));
        } else {
            set_param(params, &name, now);
        }
    }
    let old_auto = has_auto(old, old_id, value);
    let new_auto = auto_of(new_id, value);
    let old_names: BTreeSet<String> = old.iter().map(|p| p.name.to_lowercase()).collect();
    let (mut drop, mut set) = (vec![], vec![]);
    for p in params.iter() {
        let Some(kind) = order_kind(&p.name) else { continue };
        if old_names.contains(&p.name.to_lowercase()) || !matches!(kind, OrderKind::Mpn | OrderKind::Manufacturer | OrderKind::Lcsc) {
            continue;
        }
        if old_auto && new_auto.is_some() {
            let want = auto_value(new_auto.as_ref(), kind);
            if want.is_empty() {
                drop.push(p.name.clone());
            } else if p.value != want {
                set.push((p.name.clone(), want));
            }
        } else {
            drop.push(p.name.clone());
        }
    }
    params.retain(|p| !drop.iter().any(|n| n.eq_ignore_ascii_case(&p.name)));
    for (n, v) in set {
        set_param(params, &n, v);
    }
    let own: Vec<Param> = old.iter().filter(|p| {
        !p.name.starts_with('_')
            && !STANDARD.iter().any(|s| s.eq_ignore_ascii_case(&p.name))
            && order_kind(&p.name).is_none()
            && old_lib.is_none_or(|lib| !lib.iter().any(|q| q.name.eq_ignore_ascii_case(&p.name)))
    }).cloned().collect();
    for p in own {
        if !has(params, &p.name) || param(params, &p.name) != Some(p.value.as_str()) {
            set_param(params, &p.name, p.value);
        }
    }
}

struct OldUnit {
    sheet: usize,
    id: u64,
    lib_ref: String,
    params: Vec<Param>,
    lib_params: Option<Vec<Param>>,
    value: String,
    package: String,
}

struct Plan {
    designator: String,
    package: String,
    pinout: String,
    part_id: String,
    value: Option<String>,
    map: PinMap,
    units: Vec<OldUnit>,
}

fn first_component<'a>(s: &'a Session, t: &Target) -> &'a sch::Component {
    let &(si, id, _) = t.units.first().expect("a target has a unit");
    components(s).find(|c| c.0 == si && c.1 == id).map(|c| c.2).expect("the component of a target")
}

fn choose_generic(s: &Session, all: &[Target], given: &str) -> Result<&'static Generic> {
    if !given.trim().is_empty() {
        return generics::by_name(given.trim()).ok_or_else(|| Error::Refused(format!("no generic part `{}`; library.generics lists them, such as \"Resistor\"", given.trim())));
    }
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut first: Option<&'static Generic> = None;
    for t in all {
        let c = first_component(s, t);
        let Some((g, _)) = generics::of_part(&c.lib_ref) else {
            let what = if c.lib_ref.is_empty() { "a part from no library".to_string() } else { format!("library part {}", c.lib_ref) };
            return Err(Error::Refused(format!("{} is {what} and belongs to no generic part: give `generic`, such as \"Resistor\", to turn it into that generic part, or use sch.component.replace for another manufacturer part", t.designator)));
        };
        by.entry(g.name.clone()).or_default().push(t.designator.clone());
        first.get_or_insert(g);
    }
    if by.len() > 1 {
        let list = by.iter().map(|(g, ds)| format!("{} ({g})", ds.join(", "))).collect::<Vec<_>>().join("; ");
        return Err(Error::Refused(format!("parts of different generic kinds in one call: {list}; change one kind at a time, or give `generic`")));
    }
    Ok(first.expect("targets are not empty"))
}

fn current_choice(old: &str, generic: &Generic) -> Option<&'static Choice> {
    generics::of_part(old).and_then(|(g, ch)| if g.name == generic.name { ch } else { None })
}

fn pick_choice(generic: &'static Generic, package: &str, pinout: &str, current: Option<&'static Choice>) -> Result<&'static Choice> {
    let pin = pinout.trim();
    if package.trim().is_empty() {
        let Some(cur) = current else {
            return generics::choose(generic, "", pin).map_err(Error::Refused);
        };
        let pin = if pin.is_empty() { cur.pinout.as_str() } else { pin };
        return generics::choose(generic, &cur.package, pin).map_err(Error::Refused);
    }
    let pkg = package.trim();
    if !pin.is_empty() {
        return generics::choose(generic, pkg, pin).map_err(Error::Refused);
    }
    match generics::choose(generic, pkg, "") {
        Ok(ch) => Ok(ch),
        Err(first) => {
            if let Some(cur) = current.filter(|c| !c.pinout.is_empty())
                && let Ok(ch) = generics::choose(generic, pkg, &cur.pinout)
                && ch.pinout == cur.pinout
            {
                return Ok(ch);
            }
            Err(Error::Refused(first))
        }
    }
}

fn footprint_package(s: &Session, c: &sch::Component) -> String {
    c.footprints.first().cloned().filter(|f| !f.is_empty())
        .or_else(|| s.library.get(&c.lib_ref).map(|p| p.footprint.name.clone()).filter(|f| !f.is_empty()))
        .unwrap_or_else(|| c.lib_ref.clone())
}

/// The new number of each old pin, by its name. A pin with no name to go by keeps its number; a
/// connected one whose number is another function on the new part is refused, never guessed.
fn pin_map(s: &Session, netlist: &coppercraft_connect::Netlist, t: &Target, part: &Part) -> Result<PinMap> {
    let mut old_pins: Vec<(String, String)> = vec![];
    for &(si, id, _) in &t.units {
        if let Some(c) = components(s).find(|c| c.0 == si && c.1 == id).map(|c| c.2) {
            old_pins.extend(c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part).map(|p| (p.number.clone(), p.name.clone())));
        }
    }
    let new_pins: Vec<(&str, &str)> = if part.units.is_empty() {
        part.symbol.pins.iter().map(|p| (p.number.as_str(), p.name.as_str())).collect()
    } else {
        part.units.iter().flat_map(|u| u.pins.iter().map(|p| (p.number.as_str(), p.name.as_str()))).collect()
    };
    let key = |n: &str| n.trim().to_lowercase();
    let mut map = PinMap::new();
    for (num, name) in &old_pins {
        let k = key(name);
        if k.is_empty() {
            continue;
        }
        let old_count = old_pins.iter().filter(|p| key(&p.1) == k).count();
        let new_count = new_pins.iter().filter(|p| key(p.1) == k).count();
        if old_count != 1 || new_count != 1 {
            continue;
        }
        if let Some(p) = new_pins.iter().find(|p| key(p.1) == k) {
            map.insert(num.clone(), p.0.to_string());
        }
    }
    let role = |n: &str| Some(key(n)).filter(|k| !k.is_empty() && !k.chars().all(|c| c.is_ascii_digit()));
    for (num, name) in old_pins.iter().filter(|p| !map.contains_key(&p.0)) {
        let Some(new) = new_pins.iter().find(|p| p.0 == num) else { continue };
        let other = matches!((role(name), role(new.1)), (Some(a), Some(b)) if a != b);
        let connected = t.designator.ends_with('?') || netlist.net_of(&t.designator, num).is_some();
        if connected && (other || map.values().any(|n| n == num)) {
            let named = |n: &str| if n.is_empty() { "no name".to_string() } else { format!("named {n}") };
            return Err(Error::Refused(format!("{} pin {num} is {}, and pin {num} of {} is {}, so its connection cannot follow by name. Nothing was changed. Use sch.component.replace with \"part\": \"{}\" and `pins` (old number to new)", t.designator, named(name), part.id, named(new.1), part.id)));
        }
    }
    Ok(map)
}

fn make_plans(s: &Session, all: &[Target], generic: &'static Generic, package: &str, pinout: &str) -> Result<Vec<Plan>> {
    let netlist = coppercraft_connect::netlist(&s.project);
    let mut out = vec![];
    for t in all {
        let first = first_component(s, t);
        let cur = current_choice(&first.lib_ref, generic);
        let choice = pick_choice(generic, package, pinout, cur)?;
        // An older part of this very choice stays as it is.
        let id = if cur.is_some_and(|c| c.part == choice.part) { &first.lib_ref } else { &choice.part };
        let part = s.library.get(id).cloned().ok_or_else(|| Error::Refused(format!("no part `{id}` in the library (try library.search)")))?;
        let map = pin_map(s, &netlist, t, &part)?;
        let pkg = cur.map(|c| c.package.clone()).unwrap_or_else(|| footprint_package(s, first));
        let units = t.units.iter().map(|&(si, id, _)| {
            let c = components(s).find(|c| c.0 == si && c.1 == id).map(|c| c.2).expect("a target unit");
            let lib = s.library.get(&c.lib_ref);
            OldUnit {
                sheet: si, id, lib_ref: c.lib_ref.clone(), params: c.params.clone(), lib_params: lib.map(|p| p.params.clone()),
                value: param(&c.params, "Value").unwrap_or("").to_string(), package: pkg.clone(),
            }
        }).collect();
        // A part placed with no value has its library id as the value: that follows the package.
        let value = param(&first.params, "Value").map(|v| if v == first.lib_ref { part.id.clone() } else { v.to_string() });
        out.push(Plan {
            designator: t.designator.clone(), package: choice.package.clone(), pinout: choice.pinout.clone(), part_id: part.id,
            value, map, units,
        });
    }
    Ok(out)
}

cmd!(SET_PACKAGE, "sch.component.set_package", "Change Package", "Change a placed generic part to another package or pinout of the same kind, such as an 0603 resistor to an 0805. `designators` (or `sheet` and `ids`) name the parts; each must belong to a generic part (library.generics); `generic` overrides that, as \"Resistor\", and turns a manufacturer part or one of your own into it. `package` and `pinout` are as library.generics lists them: without `package` the current package stays, without `pinout` the current pinout is kept when the package offers the very same text, and otherwise you must give it. Every connection follows the pin's name (G to G, B to B, whatever the numbers) and the value, designator, place and your own parameters stay. An MPN that came from the part's value becomes the new package's, or is taken out with a warning; any other order number is taken out and named. When nothing would change it says so and changes nothing. A footprint on a board changes at the next Update PCB.", edits: true,
    example: json!({"designators": ["R1"], "generic": "Resistor", "package": "0805 (2012 metric)"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            #[serde(default, alias = "designator")]
            designators: Option<Names>,
            sheet: Option<usize>,
            #[serde(default)]
            ids: Vec<u64>,
            #[serde(default)]
            package: String,
            #[serde(default)]
            pinout: String,
            #[serde(default)]
            generic: String,
        }
        let a: A = params("sch.component.set_package", v)?;
        let names = match a.designators { Some(Names::One(n)) => vec![n], Some(Names::Many(n)) => n, None => vec![] };
        let all = replace::targets(s, &names, a.sheet, &a.ids)?;
        let generic = choose_generic(s, &all, &a.generic)?;
        let plans = make_plans(s, &all, generic, &a.package, &a.pinout)?;
        // A part that is the chosen one already keeps everything, an MPN typed for it too.
        let stays = |p: &Plan| p.units.iter().all(|u| u.lib_ref == p.part_id);
        if plans.iter().all(stays) {
            let first = &plans[0];
            let ds: Vec<&str> = plans.iter().map(|p| p.designator.as_str()).collect();
            return Ok(json!({
                "part": first.part_id, "replaced": [], "warnings": [], "generic": generic.name, "package": first.package, "pinout": first.pinout,
                "changed": false, "message": format!("nothing to change: {} is already {} ({})", ds.join(", "), first.part_id, first.package),
            }));
        }
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, p) in plans.iter().enumerate().filter(|(_, p)| !stays(p)) {
            groups.entry(p.part_id.clone()).or_default().push(i);
        }
        let values: BTreeMap<String, Option<String>> = plans.iter().map(|p| (p.designator.clone(), p.value.clone())).collect();
        let maps: BTreeMap<String, PinMap> = plans.iter().map(|p| (p.designator.clone(), p.map.clone())).collect();
        let (mut replaced, mut warnings) = (vec![], vec![]);
        for (part_id, idxs) in &groups {
            let part = s.library.get(part_id).cloned().ok_or_else(|| Error::Refused(format!("no part `{part_id}` in the library (try library.search)")))?;
            let group: Vec<Target> = idxs.iter().map(|&i| Target { designator: plans[i].designator.clone(), units: all[i].units.clone() }).collect();
            let (r, w) = replace::apply(s, &group, &part, true, |t| (values.get(&t.designator).cloned().flatten(), maps.get(&t.designator).cloned().unwrap_or_default()))?;
            replaced.extend(r);
            warnings.extend(w);
            for &i in idxs {
                let plan = &plans[i];
                for u in &plan.units {
                    if let Some(item) = s.project.sheets.get_mut(u.sheet).and_then(|sh| sh.items.iter_mut().find(|it| it.id.0 == u.id))
                        && let sch::Kind::Component(c) = &mut item.kind
                    {
                        adjust_params(&mut c.params, u, &plan.part_id, &plan.designator, &mut warnings);
                    }
                }
            }
        }
        super::variants::refresh_trust(s);
        let first = &plans[0];
        Ok(json!({"part": first.part_id, "replaced": replaced, "warnings": warnings, "generic": generic.name, "package": first.package, "pinout": first.pinout}))
    });
