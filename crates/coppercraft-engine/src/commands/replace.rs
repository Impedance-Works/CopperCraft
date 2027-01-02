//! Replace Component: swap a placed part for any other library part, pins and all. Swap Parts
//! (`sch_audit.rs`) is the narrower one for parts with the same pins.

use super::replace_keep::{self as keep, PinMap};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::contact::{CONTACT_REACH, ROUNDING, entry_point, harness_entry_point, port_ends};
use coppercraft_model::geom::{Point, distance_to_segment, pt};
use coppercraft_model::{Param, part_text, pcb, sch};
use coppercraft_parts::Part;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn all() -> Vec<&'static Command> {
    vec![&REPLACE]
}

/// The hidden component parameter listing the footprints a replaced part had, so Update PCB knows
/// the placed footprint is to be swapped and not one chosen on the board: `name`, a tab and the
/// library part it was from (older projects have only the name), with `|` between them. It starts
/// with [`DONE`] once every board has the new one; it stays to say the part was replaced here. Before
/// all that is [`IN_FILE`] once Altium's file came back with the new part.
pub(crate) const REPLACED: &str = "_Replaced";
const DONE: char = '!';
const IN_FILE: char = coppercraft_altium_import::writeback::IN_FILE;

/// The footprints `c` had before it was replaced, while a board may still have one of them.
pub(super) fn waiting(c: &sch::Component) -> Option<&str> {
    coppercraft_model::param(&c.params, REPLACED).map(|v| v.trim_start_matches(IN_FILE)).filter(|v| !v.is_empty() && !v.starts_with(DONE))
}

/// What says that a part was replaced, whether or not the boards have followed.
pub(super) fn mark(params: &[Param]) -> Option<&str> {
    coppercraft_model::param(params, REPLACED).map(|v| v.trim_start_matches([IN_FILE, DONE]))
}

/// A reload found the part in Altium's file as it was exported, when its parameters were `then`:
/// unless it was replaced once more since, it is not one to be drawn again.
pub(crate) fn settle_in_file(params: &mut [Param], then: &[Param]) {
    if mark(params).is_some() && mark(params) == mark(then) {
        params.iter_mut().filter(|p| p.name == REPLACED && !p.value.starts_with(IN_FILE)).for_each(|p| p.value.insert(0, IN_FILE));
    }
}

/// The name of a footprint in the mark, and the library part it was from.
fn entry(e: &str) -> (&str, Option<&str>) {
    e.split_once('\t').map_or((e, None), |(name, part)| (name, Some(part)))
}

/// Whether board part `on` still has one of the footprints in `old` and not `part`'s.
fn behind(b: &pcb::Board, on: &pcb::Component, old: &str, part: Option<&Part>) -> bool {
    old.split('|').any(|e| entry(e).0 == on.footprint.name) && part.is_none_or(|p| super::libsync::footprint_changes(b, on, p).is_some())
}

/// After Update PCB: the parts whose footprint is up to date on every board are done with, so one
/// chosen on a board later stays. `swapped` were just changed on `board`.
pub(super) fn settle(s: &mut Session, board: usize, swapped: &[String]) {
    let mut open: BTreeMap<&str, (&sch::Component, Vec<String>)> = BTreeMap::new();
    for (_, id, c) in components(s).filter(|(_, _, c)| waiting(c).is_some()) {
        open.entry(&c.designator).or_insert((c, vec![])).1.push(id.to_string());
    }
    open.retain(|d, (c, ids)| {
        let names = coppercraft_connect::channels::names(&s.project, d);
        let part = s.footprint_source(super::choosefp::chosen_id(c).unwrap_or(&c.lib_ref));
        let old = waiting(c).unwrap_or_default();
        !s.project.boards.iter().enumerate().any(|(i, b)| b.components.iter().any(|on| {
            let its = if on.part.is_empty() { names.contains(&on.designator) } else { on.part.rsplit('/').next().is_some_and(|k| ids.iter().any(|id| id == k)) };
            // Other pads under the new name are warned about until they are right.
            its && !(i == board && swapped.contains(&on.designator)) && (behind(b, on, old, part) || part.is_some_and(|p| p.footprint.name == on.footprint.name && super::libsync::pads_differ(b, on, p)))
        }))
    });
    let done: BTreeSet<String> = open.into_keys().map(str::to_string).collect();
    if done.is_empty() { return }
    for it in s.project.sheets.iter_mut().flat_map(|sh| &mut sh.items) {
        if matches!(&it.kind, sch::Kind::Component(c) if done.contains(&c.designator) && waiting(c).is_some())
            && let sch::Kind::Component(c) = &mut it.kind
        {
            c.params.iter_mut().filter(|p| p.name == REPLACED).for_each(|p| p.value.insert(p.value.starts_with(IN_FILE).into(), DONE));
        }
    }
}

/// Parameters every placed part gets from its library part, so none of them is the user's own.
pub(super) const STANDARD: [&str; 4] = ["Value", "Verified", "Comment", "Description"];

/// Hidden parameters saying how the part is drawn on its sheet: they stay with the part.
const DRAWN: [&str; 4] = [part_text::DESIGNATOR_TEXT, part_text::COMMENT_TEXT, sch::DESIGNATOR_OFFSET, sch::COMMENT_OFFSET];

/// The hidden parameters of `c` that a replaced part loses and the warnings should name. The chosen
/// footprint and the replaced marker are Replace's own business.
fn lost_hidden(c: &sch::Component) -> impl Iterator<Item = &str> {
    c.params.iter().map(|p| p.name.as_str()).filter(|n| n.starts_with('_') && !DRAWN.contains(n) && ![REPLACED, "_Footprint", "_FootprintName"].contains(n))
}

/// Does this parameter say what to order or where its data is? Such a one never outlives its part.
pub(super) fn order_like(name: &str) -> bool {
    let n = name.to_lowercase();
    coppercraft_model::order::order_field(name).is_some()
        || ["mpn", "manufacturer", "supplier", "lcsc", "digikey", "digi-key", "mouser", "farnell", "datasheet", "componentlink", "part number", "part no", "part #"].iter().any(|w| n.contains(w))
}

/// Could this parameter, which is kept, say how the old part is ordered (`Mfr Part`, `Vendor Code`)?
fn maybe_order(name: &str) -> bool {
    let n = name.to_lowercase();
    coppercraft_model::order::custom_order_number(name) || ["mfr", "mfg", "vendor", "distributor", "order", "stock"].iter().any(|w| n.contains(w))
}

/// What a rating is of, and the words that may stand beside it in the name of one.
const RATED: [&str; 12] = ["resistance", "capacitance", "inductance", "impedance", "tolerance", "voltage", "wattage", "current", "dielectric", "temperature", "package", "case"];
const RATED_HOW: [&str; 47] = [
    "rating", "rated", "max", "maximum", "min", "minimum", "typ", "typical", "nominal", "operating", "working", "continuous", "peak", "surge", "ripple", "saturation", "leakage", "quiescent", "forward", "reverse", "breakdown",
    "threshold", "isolation", "input", "output", "supply", "drain", "gate", "collector", "emitter", "base", "junction", "ambient", "range", "coefficient", "characteristic", "strength", "material", "type", "size", "style", "code",
    "dc", "ac", "v", "a", "ohms",
];

/// Does this parameter say what the old part itself was, and not what the user noted about it? The
/// whole name has to: `Voltage - Rated` and `Package / Case` do, `Use case` and `Current revision` do not.
fn rating(name: &str) -> bool {
    let words = words_of(name);
    let power = words.iter().any(|w| w == "power") && words.iter().all(|w| ["power", "rating", "rated", "max", "maximum", "dissipation"].contains(&w.as_str()));
    power || words.iter().any(|w| RATED.contains(&w.as_str())) && words.iter().all(|w| RATED.contains(&w.as_str()) || RATED_HOW.contains(&w.as_str()))
}

/// Could this parameter, which is kept, be a rating of the old part (`Clamping Voltage` 9V)? One
/// that is has a number.
fn maybe_rating(name: &str, value: &str) -> bool {
    value.contains(|c: char| c.is_ascii_digit()) && words_of(name).iter().any(|w| RATED.contains(&w.as_str()) || ["power", "dissipation", "rectified"].contains(&w.as_str()))
}

/// The words of a parameter's name, in small letters.
fn words_of(name: &str) -> Vec<String> {
    // Without its unit or condition: `Power (Watts)`, `Current - Drain (Id) @ 25 C`.
    let name = name.split(['(', '@']).next().unwrap_or_default();
    let mut spaced = String::new();
    for c in name.chars() {
        // `VoltageRating` is two words.
        if c.is_uppercase() && spaced.ends_with(char::is_lowercase) {
            spaced.push(' ');
        }
        spaced.push(c);
    }
    let n = spaced.to_lowercase().replace(" to source", "");
    n.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

fn has(params: &[Param], name: &str) -> bool {
    params.iter().any(|p| p.name.eq_ignore_ascii_case(name))
}

/// The new parameters of `c` as library part `part`, and those of `c` that are the user's own.
fn new_params(c: &sch::Component, old: Option<&Part>, part: &Part, value: Option<String>) -> (Vec<Param>, Vec<Param>) {
    let mut out = super::design::schematic_part_params(part, value, vec![], None, None, true);
    let mut kept = vec![];
    for p in c.params.iter().filter(|p| !p.name.starts_with('_')) {
        if has(&out, &p.name) || STANDARD.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) {
            continue;
        }
        let new = coppercraft_model::param(&out, "Value").unwrap_or_default();
        let was = coppercraft_model::param(&c.params, "Value").unwrap_or_default();
        let old_value = p.value == was && p.value != new && was.chars().any(char::is_numeric) && was.chars().any(char::is_alphabetic);
        if order_like(&p.name) || old_value || (rating(&p.name) && p.value != new) {
            // Emptied rather than removed, so that Update PCB clears the board's copy too.
            out.push(Param { name: p.name.clone(), value: String::new() });
        } else if !old.is_some_and(|o| has(&o.params, &p.name)) {
            kept.push(p.clone());
            out.push(p.clone());
        }
    }
    // The text an Altium part shows beside it and gives its board part: the new value, and never the old.
    if has(&c.params, "Comment") && !has(&out, "Comment") {
        let value = coppercraft_model::param(&out, "Value").is_some_and(|v| !v.is_empty());
        out.push(Param { name: "Comment".into(), value: if value { "=Value".into() } else { part.id.clone() } });
    }
    for p in c.params.iter().filter(|p| DRAWN.contains(&p.name.as_str())) {
        out.retain(|o| o.name != p.name);
        out.push(p.clone());
    }
    (out, kept)
}

/// The point of a line nearest to `q`: one of its corners when that is on `q`.
fn nearest(points: &[Point], q: Point) -> Option<Point> {
    let corner = points.iter().copied().find(|p| p.distance(q) <= ROUNDING);
    corner.or_else(|| points.windows(2).map(|w| {
        // A sloping piece only counts where it is.
        let p = pt(q.x.clamp(w[0].x.min(w[1].x), w[0].x.max(w[1].x)), q.y.clamp(w[0].y.min(w[1].y), w[0].y.max(w[1].y)));
        (distance_to_segment(p, w[0], w[1]), p)
    }).filter(|(off, _)| *off <= ROUNDING).map(|x| x.1).min_by(|a, b| a.distance(q).total_cmp(&b.distance(q))))
}

/// What a pin with its hot point at `at` connects to and where, leaving out the component's own
/// units. It joins what the netlist joins: all it is on, or else the nearest thing in reach, since
/// the pins of an imported part can be a few nanometres off their wires.
pub(super) fn contact_points(sheet: &sch::Sheet, at: Point, own: &[u64]) -> Vec<(u64, String, Point)> {
    let mut all = vec![];
    for it in sheet.items.iter().filter(|i| !own.contains(&i.id.0)) {
        let mut add = |p: Point, what: &dyn Fn() -> String| {
            let off = p.distance(at);
            if off <= CONTACT_REACH { all.push((off, it.id.0, what(), p)) }
        };
        match &it.kind {
            sch::Kind::Wire { points, .. } => if let Some(p) = nearest(points, at) { add(p, &|| "a wire".into()) },
            sch::Kind::PowerPort(p) => add(p.at, &|| format!("power port {}", p.net)),
            sch::Kind::NetLabel(l) => add(l.at, &|| format!("net label {}", l.text)),
            sch::Kind::Port(p) => port_ends(p).into_iter().for_each(|e| add(e, &|| format!("port {}", p.name))),
            sch::Kind::SheetSymbol(s) => s.entries.iter().for_each(|e| add(entry_point(s, e), &|| format!("sheet entry {}", e.name))),
            sch::Kind::HarnessConnector(h) => h.entries.iter().for_each(|e| add(harness_entry_point(h, e), &|| format!("harness entry {}", e.name))),
            sch::Kind::Component(c) => c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part).for_each(|p| add(c.placement.apply(p.hot()), &|| format!("pin {}.{}", c.designator, p.number))),
            _ => {}
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let on = all.iter().filter(|x| x.0 <= ROUNDING).count();
    all.truncate(on.max(1));
    all.into_iter().map(|(_, id, what, p)| (id, what, p)).collect()
}

/// [`contact_points`] without the places.
pub(super) fn contacts(sheet: &sch::Sheet, at: Point, own: &[u64]) -> BTreeSet<(u64, String)> {
    contact_points(sheet, at, own).into_iter().map(|(id, what, _)| (id, what)).collect()
}

/// The variants with something of their own to say about `designator`, in words.
fn variant_notes(s: &Session, designator: &str) -> Vec<String> {
    let mut names = coppercraft_connect::channels::names(&s.project, designator);
    names.push(designator.to_string());
    let index = coppercraft_connect::variants::Index::new(&coppercraft_connect::channels::parts(&s.project));
    let mut out = vec![];
    for def in &s.project.variants {
        // Entries are stored by part: read them by the names the sheets give those parts now.
        let v = index.view(&s.project, def, None);
        for d in names.iter().collect::<BTreeSet<_>>() {
            if v.not_fitted.contains(d) {
                out.push(format!("variant {}: {d} is not fitted", v.name));
            }
            let set: Vec<&str> = v.overrides.iter().filter(|(o, _)| o == d).map(|(_, p)| p.name.as_str()).collect();
            if !set.is_empty() {
                out.push(format!("variant {} still sets its own {} for {d}, made for the old part: check it (project.variant.alternate)", v.name, set.join(", ")));
            }
        }
    }
    out
}

/// Every placed unit of the component that item (`sheet`, `id`) belongs to.
#[derive(Clone)]
pub(super) struct Target {
    pub(super) designator: String,
    /// (sheet index, item id, unit number)
    pub(super) units: Vec<(usize, u64, u32)>,
}

pub(super) fn components(s: &Session) -> impl Iterator<Item = (usize, u64, &sch::Component)> {
    s.project.sheets.iter().enumerate().flat_map(|(i, sh)| sh.items.iter().filter_map(move |it| match &it.kind {
        sch::Kind::Component(c) => Some((i, it.id.0, c)),
        _ => None,
    }))
}

fn target(s: &Session, designator: &str) -> Option<Target> {
    // "U1A", a unit as drawn, names the whole of U1.
    let name = components(s).find(|(_, _, c)| c.designator.eq_ignore_ascii_case(designator))
        .or_else(|| components(s).find(|(_, _, c)| sch::part_designator(c).eq_ignore_ascii_case(designator)))?.2.designator.clone();
    let units = components(s).filter(|(_, _, c)| c.designator == name).map(|(sh, id, c)| (sh, id, c.part)).collect();
    Some(Target { designator: name, units })
}

pub(super) fn targets(s: &Session, designators: &[String], sheet: Option<usize>, ids: &[u64]) -> Result<Vec<Target>> {
    let mut out: Vec<Target> = vec![];
    for d in designators {
        let t = target(s, d).ok_or_else(|| super::channels::no_component(&s.project, d, &format!("no component {d} in the schematic")))?;
        if t.designator.ends_with('?') {
            return Err(Error::Refused(format!("{d} is not numbered, so several parts may be called that: annotate first (sch.tools.annotate), or name one by `sheet` and `ids`")));
        }
        out.push(t);
    }
    for &id in ids {
        let sheet = sheet.ok_or_else(|| Error::Refused("give the `sheet` the `ids` are on (inspect.list lists each sheet's objects with their ids)".into()))?;
        let c = components(s).find(|c| c.0 == sheet && c.1 == id).map(|c| c.2).ok_or_else(|| Error::Refused(format!("no component with id {id} on sheet {sheet}; inspect.list lists a sheet's objects with their ids")))?;
        out.push(match c.designator.ends_with('?') {
            false => target(s, &c.designator).expect("the component just found"),
            true if c.part_count < 2 => Target { designator: c.designator.clone(), units: vec![(sheet, id, c.part)] },
            true => return Err(Error::Refused(format!("{} is one unit of a multi-unit part: annotate first (sch.tools.annotate), so all its units are replaced together", c.designator))),
        });
    }
    let mut seen = BTreeSet::new();
    out.retain(|t| seen.insert(t.units.iter().map(|u| u.1).collect::<Vec<_>>()));
    if out.is_empty() {
        return Err(Error::Refused("name the components: `designators` ([\"R1\"]), or `sheet` and `ids`".into()));
    }
    Ok(out)
}

/// How the connections of a replaced part are treated: `Some` keeps them, with these new numbers.
type Keep<'a> = Option<&'a PinMap>;

/// The pins that would lose their connection, in words.
fn refusal(s: &str, part: &str, lost: &[(String, String, String)]) -> Error {
    let first = lost.first().map_or("1", |l| l.1.as_str());
    let list: Vec<String> = lost.iter().map(|(d, pin, why)| format!("{d} pin {pin}{why}")).collect();
    Error::Refused(format!("{s} cannot become {part} and keep every connection: {}. Nothing was changed. Say which new pin takes the place of an old one (sch.component.replace with `pins`: {{\"{first}\": \"2\"}}, old number to new), pick another part, or give `connections`: \"leave\" to swap it anyway and wire those pins yourself", list.join("; ")))
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Names {
    One(String),
    Many(Vec<String>),
}

fn replace(s: &mut Session, t: &Target, part: &Part, value: Option<&str>, pins: Keep, lost: &mut Vec<(String, String, String)>) -> Result<(Value, Vec<String>)> {
    let d = t.designator.clone();
    let units = part.unit_count();
    let over: Vec<String> = t.units.iter().filter(|u| u.2 > units).map(|u| format!("{d}{}", (b'A' + (u.2.clamp(1, 26) - 1) as u8) as char)).collect();
    if !over.is_empty() {
        return Err(Error::Refused(format!("{} has {units} unit(s) but {d} has {} placed: delete {} from the sheet first, or pick a part with at least {} units", part.id, t.units.len(), over.join(", "), t.units.iter().map(|u| u.2).max().unwrap_or(1))));
    }
    let own: Vec<u64> = t.units.iter().map(|u| u.1).collect();
    let (mut off, mut gained, mut kept) = (vec![], vec![], vec![]);
    let (mut wires, mut moved, mut cleared, mut renumbered) = (vec![], vec![], vec![], vec![]);
    let mut dropped = BTreeSet::new();
    let (mut before, mut after) = (BTreeSet::new(), BTreeSet::new());
    let (mut footprint, mut value_change, mut old_part) = (Value::Null, Value::Null, String::new());
    for &(si, id, unit) in &t.units {
        let sheet = &s.project.sheets[si];
        let Some(it) = sheet.items.iter().find(|it| it.id.0 == id) else { continue };
        let sch::Kind::Component(c) = &it.kind else { continue };
        let old = s.library.get(&c.lib_ref);
        let mut next = c.clone();
        next.symbol = part.unit(unit.max(1));
        next.lib_ref = part.id.clone();
        next.attrs.library = s.part_source(&part.id).into();
        next.description = part.description.clone();
        next.footprints = Some(part.footprint.name.clone()).filter(|f| !f.is_empty()).into_iter().collect();
        next.part_count = units;
        let (params, own_params) = new_params(c, old, part, value.map(str::to_string));
        next.params = params;
        let was_fp = c.footprints.first().cloned().unwrap_or_default();
        let fp_changed = was_fp != part.footprint.name || old.is_none_or(|o| o.footprint != part.footprint);
        let mut names: Vec<String> = waiting(c).into_iter().flat_map(|v| v.split('|')).map(str::to_string).collect();
        // Coming back to an earlier footprint: drop its old marker, or Update PCB would reset the part's
        // board-edited pads every time. One of the same name from a part with another footprint stays.
        if was_fp != part.footprint.name {
            names.retain(|e| {
                let (name, from) = entry(e);
                name != part.footprint.name || from.and_then(|id| s.footprint_source(id)).is_some_and(|p| p.footprint != part.footprint)
            });
        }
        if fp_changed && !was_fp.is_empty() && !names.iter().any(|e| entry(e).0 == was_fp) {
            let from = super::choosefp::chosen_id(c).unwrap_or(&c.lib_ref);
            names.push(if from.is_empty() || from.contains('|') { was_fp.clone() } else { format!("{was_fp}\t{from}") });
        }
        dropped.extend(lost_hidden(c).map(str::to_string));
        // With no footprint to swap, it is for the export to Altium: another symbol by the same name.
        let drawn = names.is_empty() && next.symbol != c.symbol && it.origin.as_ref().is_some_and(coppercraft_model::Origin::is_altium);
        if drawn || !names.is_empty() {
            next.params.push(Param { name: REPLACED.into(), value: if drawn { DONE.into() } else { names.join("|") } });
        }
        let shown_value = |p: &[Param]| coppercraft_model::param(p, "Value").unwrap_or("").to_string();
        footprint = json!({"old": was_fp, "new": part.footprint.name});
        value_change = json!({"old": shown_value(&c.params), "new": shown_value(&next.params)});
        old_part = c.lib_ref.clone();
        for p in own_params {
            let p = json!({"name": p.name, "value": p.value});
            if !kept.contains(&p) { kept.push(p) }
        }
        before.extend(c.symbol.pins.iter().map(|p| p.number.clone()));
        after.extend(next.symbol.pins.iter().map(|p| p.number.clone()));

        for p in &c.params {
            let p_json = json!({"name": p.name, "value": p.value});
            if !p.value.is_empty() && !STANDARD.contains(&p.name.as_str()) && next.params.iter().any(|n| n.name == p.name && n.value.is_empty()) && !cleared.contains(&p_json) { cleared.push(p_json) }
        }
        let drawn = sch::part_designator(&next);
        if let Some(map) = pins {
            match keep::fit(sheet, id, c, &mut next, &own, map) {
                Ok(w) => wires.extend(w.into_iter().map(|w| (si, w))),
                Err(l) => lost.extend(l.into_iter().map(|(pin, why)| (d.clone(), pin, why))),
            }
            renumbered.extend(keep::renumbered(c, &next, map));
            if next.placement != c.placement {
                moved.push(json!({"unit": drawn, "from": c.placement, "to": next.placement}));
            }
        }
        for old_pin in c.symbol.pins.iter().filter(|_| pins.is_none()) {
            let at = c.placement.apply(old_pin.hot());
            let was = contacts(sheet, at, &own);
            if was.is_empty() { continue }
            let now = next.symbol.pins.iter().find(|p| p.number == old_pin.number).map(|p| next.placement.apply(p.hot()));
            let still = now.map(|p| contacts(sheet, p, &own)).unwrap_or_default();
            let lost: Vec<&str> = was.difference(&still).map(|x| x.1.as_str()).collect();
            if !lost.is_empty() {
                off.push(json!({"pin": old_pin.number, "unit": drawn, "was_at": [at.x, at.y], "now_at": now.map(|p| [p.x, p.y]), "was_on": lost}));
            }
        }
        for new_pin in next.symbol.pins.iter().filter(|_| pins.is_none()) {
            let at = next.placement.apply(new_pin.hot());
            let now = contacts(sheet, at, &own);
            let was = c.symbol.pins.iter().find(|p| p.number == new_pin.number).map(|p| contacts(sheet, c.placement.apply(p.hot()), &own)).unwrap_or_default();
            let new: Vec<&str> = now.difference(&was).map(|x| x.1.as_str()).collect();
            if !new.is_empty() {
                gained.push(json!({"pin": new_pin.number, "unit": drawn, "at": [at.x, at.y], "now_on": new}));
            }
        }
        if let Some(it) = s.project.sheets[si].items.iter_mut().find(|it| it.id.0 == id) {
            it.kind = sch::Kind::Component(next);
        }
    }
    let mut wires_added = vec![];
    for (si, points) in wires {
        wires_added.push(super::push_sch(s, si, sch::Kind::Wire { points, style: Default::default() })?["id"].take());
    }
    let removed: Vec<String> = before.difference(&after).cloned().collect();
    let added: Vec<String> = after.difference(&before).cloned().collect();
    let variants = variant_notes(s, &d);

    let mut warnings = vec![];
    let words = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
    for p in &off {
        warnings.push(format!("{d} pin {} is no longer connected to {}: move the wire to the pin, or the pin to the wire", p["pin"].as_str().unwrap_or(""), words(&p["was_on"])));
    }
    for p in &gained {
        warnings.push(format!("{d} pin {} now connects to {}, which it did not before: check that is meant", p["pin"].as_str().unwrap_or(""), words(&p["now_on"])));
    }
    if !removed.is_empty() {
        warnings.push(format!("{d}: {} has no pin {}", part.id, removed.join(", ")));
    }
    if !added.is_empty() {
        warnings.push(format!("{d}: new pin(s) {} to wire up", added.join(", ")));
    }
    if value_change["old"] != value_change["new"] && value_change["old"] != "" {
        warnings.push(format!("{d}: value is now {} (was {}); change it with sch.component.set_param or in Properties if it should stay", value_change["new"], value_change["old"]));
    }
    for (pin, name, other) in renumbered {
        warnings.push(format!("{d} pin {pin} was {name}, which is pin {other} of {}: if the connection should follow the name, undo and give `pins`: {{\"{pin}\": \"{other}\"}}", part.id));
    }
    if !cleared.is_empty() {
        let list: Vec<String> = cleared.iter().map(|p| format!("{} (was {})", p["name"].as_str().unwrap_or(""), p["value"].as_str().unwrap_or(""))).collect();
        warnings.push(format!("{d}: emptied, as they described the old part: {}", list.join(", ")));
    }
    let mut ask: Vec<&str> = kept.iter().filter(|p| p["value"] != "").filter_map(|p| p["name"].as_str()).filter(|n| maybe_order(n)).collect();
    ask.dedup();
    if !ask.is_empty() {
        warnings.push(format!("{d}: {} may still say how the old part is ordered, and was kept: check it, or clear it with sch.component.set_param", ask.join(", ")));
    }
    let text = |p: &Value, k: &str| p[k].as_str().unwrap_or_default().to_string();
    let rated: BTreeSet<String> = kept.iter().map(|p| (text(p, "name"), text(p, "value"))).filter(|(n, v)| !maybe_order(n) && maybe_rating(n, v)).map(|(n, v)| format!("{n} ({v})")).collect();
    if !rated.is_empty() {
        warnings.push(format!("{d}: {} may describe the old part, and was kept: check it, or clear it with sch.component.set_param", rated.into_iter().collect::<Vec<_>>().join(", ")));
    }
    warnings.extend(variants.iter().cloned());
    if !dropped.is_empty() {
        warnings.push(format!("{d}: hidden parameter(s) of the old part not carried over: {}", dropped.into_iter().collect::<Vec<_>>().join(", ")));
    }
    let boards = coppercraft_connect::channels::names(&s.project, &d);
    if s.project.boards.iter().any(|b| b.components.iter().any(|c| boards.contains(&c.designator))) {
        warnings.push(format!("{d} is on the board: run Design > Update PCB (pcb.update_from_schematic) to swap its footprint"));
    }
    let out = json!({"designator": d, "old_part": old_part, "ids": own, "footprint": footprint, "value": value_change, "kept_parameters": kept, "cleared_parameters": cleared, "moved": moved, "wires_added": wires_added,
        "pins_off_wire": off, "pins_new_contacts": gained, "pins_removed": removed, "pins_added": added, "variants": variants});
    Ok((out, warnings))
}

/// Each target as the netlist names it, before it is replaced by `part`.
fn swapped(s: &Session, all: &[Target], part: &Part, map: &PinMap) -> Vec<keep::Swapped> {
    // Parts still called "R?" share their name in the netlist, so only their wires can be compared.
    all.iter().filter(|t| !t.designator.ends_with('?')).map(|t| {
        let units: BTreeSet<u32> = t.units.iter().map(|u| u.2.max(1)).collect();
        let new: Vec<sch::Pin> = units.iter().flat_map(|u| part.unit(*u).pins).collect();
        let imported = t.units.first().is_some_and(|u| s.project.sheets[u.0].is_imported());
        keep::Swapped {
            names: coppercraft_connect::channels::names(&s.project, &t.designator).into_iter().chain([t.designator.clone()]).collect(),
            old_pins: components(s).filter(|c| t.units.iter().any(|u| (u.0, u.1) == (c.0, c.1))).flat_map(|c| c.2.symbol.pins.iter().map(|p| p.number.clone())).collect(),
            by_name: new.iter().filter(|p| p.power_net_on(imported).is_some()).map(|p| p.number.clone()).collect(),
            new_pins: new.into_iter().map(|p| p.number).collect(),
            map: map.clone(),
        }
    }).collect()
}

/// `pins` as given, with numbers or text, checked against the parts.
fn pin_map(pins: BTreeMap<String, Value>, parts: &[keep::Swapped], part: &Part) -> Result<PinMap> {
    let map: PinMap = pins.into_iter().map(|(k, v)| (k, v.as_str().map_or_else(|| v.to_string(), str::to_string))).collect();
    for (old, new) in &map {
        if !parts.is_empty() && !parts.iter().any(|p| p.old_pins.contains(old)) {
            return Err(Error::Refused(format!("`pins` names old pin {old}, which none of these parts has: give old number to new, such as {{\"1\": \"2\"}} (inspect.pins lists a part's pins)")));
        }
        if !parts.is_empty() && !parts.iter().any(|p| p.new_pins.contains(new)) {
            return Err(Error::Refused(format!("`pins` puts old pin {old} on pin {new}, which {} does not have", part.id)));
        }
    }
    Ok(map)
}

#[derive(Deserialize, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Connections {
    #[default]
    Keep,
    Leave,
}

/// Replace every target with `part`, keeping its connections as `plan` maps its pins. Refuses,
/// changing nothing, when a net of a replaced part would differ.
pub(super) fn apply(
    s: &mut Session,
    all: &[Target],
    part: &Part,
    keeps: bool,
    mut plan: impl FnMut(&Target) -> (Option<String>, PinMap),
) -> Result<(Vec<Value>, Vec<String>)> {
    let before = keeps.then(|| coppercraft_connect::netlist(&s.project));
    let (mut replaced, mut warnings, mut lost) = (vec![], vec![], vec![]);
    let mut parts = vec![];
    for t in all {
        let (value, map) = plan(t);
        parts.extend(swapped(s, std::slice::from_ref(t), part, &map));
        let (r, w) = replace(s, t, part, value.as_deref(), keeps.then_some(&map), &mut lost)?;
        replaced.push(r);
        warnings.extend(w);
    }
    if let Some(before) = before {
        if lost.is_empty() {
            lost = keep::changed(&before, &coppercraft_connect::netlist(&s.project), &parts);
        }
        if !lost.is_empty() {
            for (d, pin, why) in &mut lost {
                let net = before.net_of(d, pin).filter(|_| !d.ends_with('?')).map(|n| format!(" (net {n})")).unwrap_or_default();
                *why = format!("{net}: {why}");
            }
            let names: Vec<&str> = all.iter().map(|t| t.designator.as_str()).filter(|n| lost.iter().any(|l| l.0 == *n || l.0.starts_with(n))).collect();
            return Err(refusal(&names.join(", "), &part.id, &lost));
        }
    }
    Ok((replaced, warnings))
}

cmd!(REPLACE, "sch.component.replace", "Replace Component", "Swap placed components for another library part. `designators` (or `sheet` and `ids`) become library part `part`; all units of a multi-unit part go together. Every pin keeps its connection: when the new symbol's pins are elsewhere it is moved or turned onto the wires (`moved`), or short wires are drawn (`wires_added`). If a connected pin cannot keep its net the command refuses, names each such pin and changes nothing. `pins` ({\"1\": \"3\"}, old number to new) says which new pin takes over when the numbers differ. `connections`: \"leave\" moves and draws nothing and swaps the part anyway: `pins_off_wire`, `pins_new_contacts` and `warnings` say what to wire. Each part keeps its id, designator, DNP and the parameters you added yourself (`kept_parameters`); symbol, footprint, value (or `value`), description, order numbers and datasheet are the new part's, and what else described the old part, such as its resistance or tolerance, is emptied (`cleared_parameters`). A placed footprint changes at the next Update PCB.", edits: true,
    example: json!({"designators": ["R1"], "part": "RES-0805"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default, alias = "designator")] designators: Option<Names>, sheet: Option<usize>, #[serde(default)] ids: Vec<u64>, part: String, value: Option<String>, #[serde(default)] connections: Connections, #[serde(default)] pins: BTreeMap<String, Value> }
        let a: A = params("sch.component.replace", v)?;
        let part = s.library.get(&a.part).cloned().ok_or_else(|| Error::Refused(format!("no part `{}` in the library (try library.search)", a.part)))?;
        let names = match a.designators { Some(Names::One(n)) => vec![n], Some(Names::Many(n)) => n, None => vec![] };
        let all = targets(s, &names, a.sheet, &a.ids)?;
        let keeps = a.connections == Connections::Keep;
        if !keeps && !a.pins.is_empty() {
            return Err(Error::Refused("`pins` says how connections are kept, and `connections` is \"leave\": give one of them".into()));
        }
        let check = swapped(s, &all, &part, &PinMap::new());
        let map = pin_map(a.pins, &check, &part)?;
        let (replaced, warnings) = apply(s, &all, &part, keeps, |_| (a.value.clone(), map.clone()))?;
        super::variants::refresh_trust(s);
        Ok(json!({"part": part.id, "replaced": replaced, "warnings": warnings}))
    });

/// Before Update PCB: give each board part whose schematic part was replaced the new footprint,
/// where it stands, if `gate` allows it. Returns the designators changed.
pub(super) fn swap_footprints(s: &mut Session, board: usize, gate: &mut super::eco::Gate) -> Result<Vec<String>> {
    const KIND: super::eco::Kind = super::eco::Kind::ChangeFootprint;
    let Some(b) = s.project.boards.get(board) else { return Ok(vec![]) };
    let design = coppercraft_connect::channels::expand(&s.project);
    let mut todo = vec![];
    for w in super::channels::wanted(&design) {
        let c = &w.part;
        let Some(old) = waiting(c) else { continue };
        let id = super::choosefp::chosen_id(c).unwrap_or(&c.lib_ref);
        let Some(part) = s.footprint_source(id).filter(|p| !p.symbol_only()) else { continue };
        let Some(on) = b.components.iter().find(|k| k.designator == c.designator) else { continue };
        if behind(b, on, old, Some(part)) && gate.may(KIND, &c.designator) {
            todo.push((c.designator.clone(), part.id.clone(), part.footprint.name.clone()));
        }
    }
    let set = s.command("pcb.component.set").expect("registered PCB component command").run;
    let mut done = vec![];
    for (d, part, name) in todo {
        match set(s, json!({"board": board, "designator": d, "footprint": part})) {
            Ok(_) => done.push(d),
            Err(e) => gate.fail(KIND, &d, Some(name), e)?,
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::{param, sch};
    use serde_json::json;

    fn part<'a>(s: &'a Session, designator: &str) -> (u64, &'a sch::Component) {
        super::components(s).find(|c| c.2.designator == designator).map(|c| (c.1, c.2)).unwrap()
    }

    fn part_name(library: &coppercraft_parts::Library, id: &str) -> String {
        library.get(id).unwrap().footprint.name.clone()
    }

    fn wide_0603(s: &Session) -> coppercraft_parts::Part {
        let mut part = s.library.get("RES-0603").unwrap().clone();
        part.id = "RES-0603-WIDE".into();
        for i in &mut part.footprint.items {
            if let coppercraft_model::pcb::Kind::Pad(p) = &mut i.kind {
                p.size.x += 200_000;
            }
        }
        part
    }

    fn pad_sizes(f: &coppercraft_model::pcb::Footprint) -> Vec<coppercraft_model::geom::Point> {
        f.items.iter().filter_map(|i| match &i.kind { coppercraft_model::pcb::Kind::Pad(p) => Some(p.size), _ => None }).collect()
    }

    #[test]
    fn replace_takes_the_new_parts_fields_and_update_pcb_swaps_the_footprint() {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "rotation": 90, "designator": "R1", "mpn": "OLD-MPN", "params": [{"name": "Datasheet", "value": "old.pdf"}]})).unwrap();
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Shelf", "value": "A3"})).unwrap();
        let (id, c) = part(&s, "R1");
        let (placement, pin) = (c.placement, c.placement.apply(c.symbol.pins[0].hot()));
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[pin.x, pin.y], [pin.x + 2_540_000, pin.y]]})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let at = s.project.boards[0].components[0].placement;
        let before = (s.project.sheets.clone(), s.project.boards.clone());

        let r = s.run("sch.component.replace", json!({"designator": "R1", "part": "SOIC-8", "connections": "leave"})).unwrap();
        let (new_id, c) = part(&s, "R1");
        assert_eq!((new_id, c.placement, c.lib_ref.as_str()), (id, placement, "SOIC-8"));
        assert_ne!(param(&c.params, "MPN"), Some("OLD-MPN"));
        assert_ne!(param(&c.params, "Datasheet"), Some("old.pdf"));
        assert_eq!(param(&c.params, "Shelf"), Some("A3"));
        let r1 = &r["replaced"][0];
        assert_eq!(r1["kept_parameters"], json!([{"name": "Shelf", "value": "A3"}]), "{r}");
        assert_eq!(r1["pins_off_wire"][0]["pin"], "1", "{r}");
        assert_eq!(r1["pins_added"].as_array().unwrap().len(), 6, "{r}");
        assert!(s.project.boards == before.1, "the board waits for Update PCB");

        let u = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(u["swapped_footprints"], json!(["R1"]), "{u}");
        let on = &s.project.boards[0].components[0];
        assert_eq!(on.footprint.name, s.library.get("SOIC-8").unwrap().footprint.name);
        assert_eq!(on.placement, at);
        assert_ne!(param(&on.params, "MPN"), Some("OLD-MPN"));

        s.run("edit.undo", json!({})).unwrap();
        s.run("edit.undo", json!({})).unwrap();
        assert!(s.project.sheets == before.0 && s.project.boards == before.1, "one undo each restores everything");
    }

    #[test]
    fn a_rating_that_is_kept_is_named() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        for (name, value) in [("Clamping Voltage", "9V"), ("Power Dissipation", "1W"), ("Use Case", "shunt"), ("Shelf", "A3")] {
            s.run("sch.component.set_param", json!({"designator": "R1", "name": name, "value": value})).unwrap();
        }
        let r = s.run("sch.component.replace", json!({"designator": "R1", "part": "RES-0805"})).unwrap();
        let said: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(serde_json::Value::as_str).filter(|w| w.contains("may describe the old part")).collect();
        assert_eq!(said, ["R1: Clamping Voltage (9V) may describe the old part, and was kept: check it, or clear it with sch.component.set_param"]);
        assert_eq!(param(&part(&s, "R1").1.params, "Power Dissipation"), Some(""), "it can only be the old part's");
    }

    #[test]
    fn placed_text_is_carried_over_and_other_hidden_parameters_are_named() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        for (which, x) in [("designator", "1200mil"), ("comment", "1400mil")] {
            s.run("sch.label.set", json!({"designator": "R1", "which": which, "at": [x, "1100mil"], "rotation": 90, "size": "80mil", "font": "Liberation Sans"})).unwrap();
        }
        if let sch::Kind::Component(c) = &mut s.project.sheets[0].items[0].kind {
            for name in [sch::DESIGNATOR_OFFSET, sch::COMMENT_OFFSET, "_Imported"] {
                c.params.push(coppercraft_model::Param { name: name.into(), value: "0,635000".into() });
            }
        }
        let drawn = |s: &Session| {
            let sheet = &s.project.sheets[0];
            let c = part(s, "R1").1;
            let texts: Vec<_> = super::DRAWN.iter().map(|n| param(&c.params, n).map(str::to_string)).collect();
            (texts, sch::LabelRoom::new(sheet).labels(c))
        };
        let before = drawn(&s);
        assert!(before.0.iter().all(Option::is_some));
        let r = s.run("sch.component.replace", json!({"designator": "R1", "part": "RES-0805"})).unwrap();
        let after = drawn(&s);
        assert_eq!(after.0, before.0);
        assert_eq!((after.1.0, after.1.1.map(|l| (l.at, l.angle, l.size))), (before.1.0, before.1.1.map(|l| (l.at, l.angle, l.size))));
        assert_eq!(param(&part(&s, "R1").1.params, "_Imported"), None);
        assert!(r["warnings"].to_string().contains("not carried over: _Imported"), "{r}");
    }

    #[test]
    fn replacing_back_leaves_later_pad_edits_alone() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        for p in ["RES-0805", "RES-0603"] {
            s.run("sch.component.replace", json!({"designator": "R1", "part": p})).unwrap();
            s.run("pcb.update_from_schematic", json!({})).unwrap();
        }
        assert_eq!(s.project.boards[0].components[0].footprint.name, s.library.get("RES-0603").unwrap().footprint.name);
        let pad = s.project.boards[0].components[0].footprint.items.iter_mut().find_map(|i| match &mut i.kind { coppercraft_model::pcb::Kind::Pad(p) => Some(p), _ => None }).unwrap();
        pad.size.x += 100_000;
        let edited = s.project.boards[0].components[0].footprint.clone();
        let u = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert!(u.get("swapped_footprints").is_none(), "{u}");
        assert!(s.project.boards[0].components[0].footprint == edited);
    }

    #[test]
    fn same_footprint_name_with_other_pads_is_still_swapped() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        let other = wide_0603(&s);
        let wide = pad_sizes(&other.footprint);
        let mut same = other.clone();
        same.id = "RES-0603-WIDE-2".into();
        s.library.add([other, same]);
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        // A second replace with identical pads, before the board is updated, keeps the mark.
        for p in ["RES-0603-WIDE", "RES-0603-WIDE-2"] {
            s.run("sch.component.replace", json!({"designator": "R1", "part": p})).unwrap();
        }
        let u = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(u["swapped_footprints"], json!(["R1"]), "{u}");
        assert_eq!(pad_sizes(&s.project.boards[0].components[0].footprint), wide);
    }

    #[test]
    fn old_pads_kept_under_the_wanted_name_are_warned_about_until_fixed() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        let wide = wide_0603(&s);
        let wanted = pad_sizes(&wide.footprint);
        s.library.add([wide]);
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let warned = |u: &serde_json::Value| u["warnings"].to_string().contains("R1: its pads on the board differ");
        s.run("sch.component.replace", json!({"designator": "R1", "part": "RES-0805"})).unwrap();
        let u = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert!(!warned(&u), "an ordinary replace: {u}");
        for p in ["RES-0805", "RES-0603"] {
            s.run("sch.component.replace", json!({"designator": "R1", "part": p})).unwrap();
        }
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        // Back on 0603: replace to 0805 and on to the wide 0603 with no update in between, in an
        // older project, whose mark does not say which 0603 the board has.
        for p in ["RES-0805", "RES-0603-WIDE"] {
            s.run("sch.component.replace", json!({"designator": "R1", "part": p})).unwrap();
        }
        if let sch::Kind::Component(c) = &mut s.project.sheets[0].items[0].kind {
            c.params.iter_mut().filter(|p| p.name == super::REPLACED).for_each(|p| p.value = part_name(&s.library, "RES-0805"));
        }
        for _ in 0..2 {
            let u = s.run("pcb.update_from_schematic", json!({})).unwrap();
            assert!(warned(&u), "{u}");
            assert!(u["warnings"].to_string().contains(r#"pcb.component.set {\"designator\": \"R1\", \"footprint\": \"RES-0603-WIDE\"}"#), "{u}");
        }
        assert_ne!(pad_sizes(&s.project.boards[0].components[0].footprint), wanted);
        s.run("pcb.component.set", json!({"designator": "R1", "footprint": "RES-0603-WIDE"})).unwrap();
        assert_eq!(pad_sizes(&s.project.boards[0].components[0].footprint), wanted);
        let u = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert!(!warned(&u), "{u}");
    }

    #[test]
    fn a_footprint_that_repeats_a_pad_number_is_the_librarys_until_edited() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("sch.component.replace", json!({"designator": "R1", "part": "SOT-223"})).unwrap();
        for _ in 0..2 {
            let u = s.run("pcb.update_from_schematic", json!({})).unwrap();
            assert!(!u["warnings"].to_string().contains("pads on the board differ"), "{u}");
        }
        let differ = |s: &Session| super::super::libsync::pads_differ(&s.project.boards[0], &s.project.boards[0].components[0], s.library.get("SOT-223").unwrap());
        assert!(!differ(&s));
        let pad = s.project.boards[0].components[0].footprint.items.iter_mut().rev().find_map(|i| match &mut i.kind { coppercraft_model::pcb::Kind::Pad(p) if p.name == "2" => Some(p), _ => None }).unwrap();
        pad.size.x += 100_000;
        assert!(differ(&s));
        // The swap was made, so the edit is the board's own and not something to put right.
        let u = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert!(!u["warnings"].to_string().contains("pads on the board differ"), "{u}");
    }

    #[test]
    fn units_that_do_not_fit_are_refused_and_nothing_changes() {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for x in ["1000mil", "3000mil"] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": [x, "1000mil"], "designator": "U1"})).unwrap();
        }
        let before = s.project.sheets.clone();
        let e = s.run("sch.component.replace", json!({"designators": ["U1A"], "part": "RES-0603"})).unwrap_err().to_string();
        assert!(e.contains("delete U1B"), "{e}");
        assert!(s.project.sheets == before);
        assert!(s.run("sch.component.replace", json!({"designators": ["U9"], "part": "RES-0603"})).is_err());
        s.run("sch.component.replace", json!({"designators": ["U1B"], "part": "OPAMP-DUAL-SOIC8"})).unwrap();
        assert_eq!(super::components(&s).filter(|c| c.2.lib_ref == "OPAMP-DUAL-SOIC8").count(), 2);
    }
}
