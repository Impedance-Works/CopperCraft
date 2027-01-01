//! Building a design from scratch: place parts, wire them, push to the board, route, outline.

use super::eco::Kind as Eco;
use super::sheets::set_param;
use coppercraft_model::change_order::Direction;
use super::{Len, P, board_mut, push_sch};
use crate::{no_params, Command, Error, Result, Session, params};
use coppercraft_model::geom::{Coord, Placement, Point, Rect, mm, pt};
use coppercraft_model::{Param, pcb, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_PLACE_PART, &SCH_PART_SWITCH, &SCH_CONNECT, &INSPECT_PINS, &DESIGN_NETLIST, &PCB_UPDATE, &PCB_OUTLINE_RECT, &LIB_SEARCH, &EXPORT_GERBERS, &PCB_DRC, &OUTJOB_RUN]
}

/// "R1.2" -> ("R1", "2").
pub(crate) fn pin_ref(s: &str) -> Result<(&str, &str)> {
    s.rsplit_once('.').ok_or_else(|| Error::Refused(format!("`{s}` is not a pin (write it as R1.2)")))
}

/// For a pin reference that matched no number: when it is a pin's name, the numbers to use.
pub(crate) fn name_hint(p: &coppercraft_model::Project, des: &str, name: &str) -> String {
    let mut refs: Vec<String> = p.sch_components().filter(|(_, c)| c.designator == des)
        .flat_map(|(_, c)| c.symbol.pins.iter().filter(|q| (q.part == 0 || q.part == c.part) && q.name.eq_ignore_ascii_case(name)).map(|q| format!("{des}.{}", q.number)))
        .collect();
    refs.dedup();
    if refs.is_empty() { String::new() } else { format!(": {name} is a pin name, and pins are written by number: {} (connect each one)", refs.join(", ")) }
}

/// Where a schematic pin's wire end is, and the sheet it is on. `R1.1` is pin 1 of the drawn R1;
/// `R1.2.1`, pin 1 of its second channel, is the same pin on the sheet.
fn sch_pin(s: &Session, r: &str) -> Result<(usize, Point)> {
    let (des, num) = pin_ref(r)?;
    let des = &super::channels::drawn(&s.project, des);
    for (si, sheet) in s.project.sheets.iter().enumerate() {
        for item in &sheet.items {
            if let sch::Kind::Component(c) = &item.kind
                && c.designator == *des
                && let Some(p) = c.symbol.pins.iter().find(|p| p.number == num && (p.part == 0 || p.part == c.part))
            {
                return Ok((si, c.placement.apply(p.hot())));
            }
        }
    }
    Err(Error::Refused(format!("no schematic pin {r}{}", name_hint(&s.project, des, num))))
}

cmd!(LIB_SEARCH, "library.search", "Search Parts", "Search the parts library by words in the id, MPN, description or parameters, best match first (every word must match; a misspelt word like resitor still finds the part, and equal terms like PMOS and P-channel find the same parts). Narrow it with `package` (a word of the footprint name: 0603, SOIC), `category` (Resistor, Capacitor, Inductor, Diode, Transistor, IC, Crystal, Connector, Switch...), `trust` (verified, reference-checked or unverified), `has_mpn` and `params` ({\"Tolerance\": \"1%\"}). Gives at most `limit` parts (default 25) as `{id, mpn, manufacturer, description, category, package, trust, pins (a count), params, source, duplicate_mpn}`; `pins: true` adds the pin list. `duplicate_mpn` is true when another part with a different id has the same MPN. A part that is one package and pinout of a generic part also has `generic`: `{name, package, pinout}`; library.generics lists the generic parts.", edits: false, effect: Reads,
    example: json!({"query": "0603 res", "category": "Resistor", "has_mpn": true, "limit": 10}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            #[serde(default)] query: String,
            #[serde(default)] package: String,
            #[serde(default)] category: String,
            trust: Option<String>,
            has_mpn: Option<bool>,
            #[serde(default)] params: std::collections::BTreeMap<String, String>,
            limit: Option<usize>,
            #[serde(default)] pins: bool,
        }
        let a: A = params("library.search", v)?;
        let trust = match a.trust.as_deref().map(|t| t.to_lowercase()) {
            None => None,
            Some(t) if t == "verified" => Some(coppercraft_parts::Trust::Verified),
            Some(t) if t == "reference-checked" || t == "reference_checked" => Some(coppercraft_parts::Trust::ReferenceChecked),
            Some(t) if t == "unverified" => Some(coppercraft_parts::Trust::Unverified),
            Some(t) => return Err(Error::Refused(format!("trust is `verified`, `reference-checked` or `unverified`, not `{t}`"))),
        };
        let filter = coppercraft_parts::Filter { package: a.package, category: a.category, trust, has_mpn: a.has_mpn, params: a.params.into_iter().collect() };
        let dup = s.library.duplicate_mpns();
        let limit = a.limit.unwrap_or(25);
        let hits = s.library.hits_filtered(&a.query, &filter);
        Ok(Value::Array(hits.into_iter().take(limit).map(|i| {
            let p = &s.library.parts[i];
            let mut o = json!({"id": p.id, "mpn": p.mpn, "manufacturer": p.manufacturer, "description": p.description, "prefix": p.prefix, "category": p.category(), "package": p.footprint.name, "footprint": p.footprint.name,
                "trust": p.trust().label(), "pins": p.pins().count(), "params": p.params.iter().map(|q| json!({"name": q.name, "value": q.value})).collect::<Vec<_>>(),
                "source": s.part_source(&p.id), "duplicate_mpn": dup.contains(&p.mpn.trim().to_lowercase())});
            if a.pins {
                o["pins"] = json!(p.pins().map(|q| json!({"number": q.number, "name": q.name})).collect::<Vec<_>>());
            }
            if let Some((g, c)) = coppercraft_parts::generics::of_part(&p.id) {
                let (package, pinout) = c.map_or(("", ""), |c| (c.package.as_str(), c.pinout.as_str()));
                o["generic"] = json!({"name": g.name, "package": package, "pinout": pinout});
            }
            o
        }).collect()))
    });

cmd!(SCH_PLACE_PART, "sch.place.part", "Part", "Place a library part by id, or a generic part by name (library.generics lists them) with its `package` and `pinout`; a package with more than one pinout needs the pinout from the datasheet of the part you will buy, and `pinout: \"later\"` draws the sheet now with no footprint until its package and pinout are chosen before the board. The designator defaults to the part's prefix and `?` (annotate later). `mpn` (and `manufacturer`) give the orderable part number when the library has none for this value; `find_mpn` false leaves out the MPN and manufacturer filled in for a value; `params` ([{\"name\", \"value\"}]) sets any other parameter. Both win over the library's own. With `inline` true a two-pin part that lands on a wire with both pins sits in line with it: the piece of wire between its pins is taken out, unless something else joins the wire there, and `wires_split` says which wire was cut and the ids left. Without it the wire stays and `warnings` says the part is shorted out. `shorted` names a part whose pins a wire still joins. Headers and connectors, whose pins point the same way, are never cut into a wire.", edits: true,
    example: json!({"sheet": 0, "part": "RES-0603", "at": ["1500mil", "1200mil"], "rotation": 0, "designator": "R1", "value": "12k 1%", "mpn": "RC0603FR-0712KL", "manufacturer": "Yageo"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, part: String, at: P, #[serde(default)] rotation: f64, #[serde(default)] mirror: bool, designator: Option<String>, value: Option<String>, #[serde(default)] params: Vec<Param>, mpn: Option<String>, manufacturer: Option<String>, unit: Option<u32>, #[serde(default)] inline: bool, package: Option<String>, pinout: Option<String>, find_mpn: Option<bool> }
        let a: A = params("sch.place.part", v)?;
        if a.designator.as_deref().is_some_and(|d| d.trim().is_empty()) {
            return Err(Error::Refused("a `designator` cannot be empty; leave it out for the part's prefix with \"?\"".into()));
        }
        if a.params.iter().any(|p| p.name.trim().is_empty()) {
            return Err(Error::Refused("give each parameter in `params` a name, such as \"Tolerance\"".into()));
        }
        let part = super::generics::place_part(&s.library, &a.part, a.package.as_deref(), a.pinout.as_deref())?;
        let ps = schematic_part_params(&part, a.value, a.params, a.mpn, a.manufacturer, a.find_mpn.unwrap_or(true));
        let designator = a.designator.unwrap_or(format!("{}?", part.prefix));
        let placement = Placement { at: a.at.pt(), rotation: a.rotation, mirror: a.mirror };
        // A multi-unit part (a dual op-amp) places one unit at a time. Without `unit`, the next
        // unit of this designator that is not on a sheet yet goes down.
        let unit = match a.unit {
            Some(u) if (1..=part.unit_count()).contains(&u) => u,
            Some(u) => return Err(Error::Refused(format!("{} has {} unit(s), not {u}", part.id, part.unit_count()))),
            None => next_unit(&s.project, &part, &designator).map_err(Error::Refused)?,
        };
        let units = part.unit_count();
        if !designator.ends_with('?') && s.project.sch_components().any(|(_, c)| c.designator == designator && c.lib_ref == part.id && c.part == unit) {
            return Err(Error::Refused(format!("unit {unit} of {designator} is already placed")));
        }
        let symbol = part.unit(unit);
        let pins: Vec<Value> = symbol.pins.iter().map(|p| json!({"pin": p.number, "name": p.name, "at": placement.apply(p.hot())})).collect();
        let attrs = sch::PartAttrs { kind: part.part_type(), library: s.part_source(&part.id).into(), ..Default::default() };
        let comp = sch::Component { designator: designator.clone(), part: unit, part_count: units, placement, symbol, lib_ref: part.id.clone(), description: part.description, params: ps, footprints: Some(part.footprint.name).filter(|f| !f.is_empty()).into_iter().collect(), unique_id: String::new(), shown: None, attrs };
        let before = s.project.clone();
        let mut out = push_sch(s, a.sheet, sch::Kind::Component(comp))?;
        if let Some(id) = out["id"].as_u64() { super::inline::landed(s, &before, &[crate::Sel::Sheet { sheet: a.sheet, id }], a.inline, &mut out)? }
        // New text goes clear of what is already there.
        if let Some(id) = out["id"].as_u64() && let Some(sheet) = s.project.sheets.get_mut(a.sheet) {
            super::labels::tidy_sheet(sheet, Some(&[coppercraft_model::Id(id)]), false, &mut vec![], &mut vec![]);
        }
        out["designator"] = json!(designator);
        out["part"] = json!(part.id);
        out["unit"] = json!(unit);
        out["pins"] = json!(pins);
        Ok(out)
    });

/// Resolve the same component parameters for the placement preview and the committed part.
pub fn schematic_part_params(part: &coppercraft_parts::Part, value: Option<String>, overrides: Vec<Param>, mpn: Option<String>, manufacturer: Option<String>, find_mpn: bool) -> Vec<Param> {
    let mut ps = part.params.clone();
    let has_value = ps.iter().any(|p| p.name.eq_ignore_ascii_case("Value") && !p.value.trim().is_empty());
    if let Some(v) = value {
        set_param(&mut ps, "Value", v);
    } else if !has_value {
        let default = part.default_value();
        if !default.is_empty() {
            set_param(&mut ps, "Value", default);
        }
    }
    if !part.mpn.is_empty() { set_param(&mut ps, "MPN", part.mpn.clone()) }
    // Caller values take precedence over the library fields.
    for p in overrides { set_param(&mut ps, &p.name, p.value) }
    if let Some(m) = mpn { set_param(&mut ps, "MPN", m) }
    if let Some(m) = manufacturer { set_param(&mut ps, "Manufacturer", m) }
    set_param(&mut ps, "Verified", part.trust().label().into());
    if !part.datasheet.is_empty() && !has_datasheet(&ps) { set_param(&mut ps, "Datasheet", part.datasheet.clone()) }
    let value = ps.iter().find(|p| p.name.eq_ignore_ascii_case("Value")).map(|p| p.value.as_str()).unwrap_or_default();
    if find_mpn && !ps.iter().any(|p| p.name.eq_ignore_ascii_case("MPN") && !p.value.is_empty()) && let Some((manufacturer, mpn)) = coppercraft_parts::mpn::mpn_for(&part.id, value) {
        ps.push(Param { name: "MPN".into(), value: mpn });
        if !ps.iter().any(|p| p.name.eq_ignore_ascii_case("Manufacturer")) { ps.push(Param { name: "Manufacturer".into(), value: manufacturer.into() }) }
    }
    if !ps.iter().any(|p| p.name.eq_ignore_ascii_case("LCSC") && !p.value.is_empty()) && let Some(mpn) = ps.iter().find(|p| p.name.eq_ignore_ascii_case("MPN")) && let Some(c) = coppercraft_parts::lcsc::lcsc_for(&mpn.value) {
        ps.retain(|p| !p.name.eq_ignore_ascii_case("LCSC"));
        ps.push(Param { name: "LCSC".into(), value: c.into() });
    }
    if !part.manufacturer.is_empty() && !ps.iter().any(|p| p.name.eq_ignore_ascii_case("Manufacturer")) {
        ps.push(Param { name: "Manufacturer".into(), value: part.manufacturer.clone() });
    }
    ps
}

/// The unit of `part` that sch.place.part puts down next for `designator` when none is given:
/// the first unit of that designator not on a sheet yet. Unnumbered (`U?`) units pair up the way
/// annotate will pair them. Refused when every unit of a numbered designator is placed.
pub fn next_unit(project: &coppercraft_model::Project, part: &coppercraft_parts::Part, designator: &str) -> std::result::Result<u32, String> {
    let units = part.unit_count();
    let placed: Vec<u32> = project.sch_components().filter(|(_, c)| c.designator == designator && c.lib_ref == part.id).map(|(_, c)| c.part).collect();
    if designator.ends_with('?') {
        let mut groups: Vec<Vec<u32>> = vec![];
        for u in &placed {
            match groups.iter_mut().find(|g| !g.contains(u) && g.len() < units as usize) {
                Some(g) => g.push(*u),
                None => groups.push(vec![*u]),
            }
        }
        return Ok(groups.iter().find(|g| g.len() < units as usize).and_then(|g| (1..=units).find(|u| !g.contains(u))).unwrap_or(1));
    }
    (1..=units).find(|u| !placed.contains(u)).ok_or_else(|| format!("all {units} units of {designator} are already placed; give the next part another designator"))
}

cmd!(SCH_PART_SWITCH, "sch.part.switch", "Switch Part", "Show another unit of a placed multi-unit component (a dual op-amp's A or B): name it by `sheet` and `id`, or by `designator` as drawn (\"U1A\"). `unit` is a number from 1, \"next\" (the default) or \"previous\", wrapping round. It keeps its place, rotation and parameters; wires stay where they are, so check the new pins meet them. When another placed component of the same designator already shows that unit, the two swap units.", edits: true,
    example: json!({"designator": "U1A", "unit": "next"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize>, id: Option<u64>, designator: Option<String>, #[serde(default)] unit: Option<Value> }
        let a: A = params("sch.part.switch", v)?;
        let (sheet, id) = match (a.sheet, a.id, &a.designator) {
            (Some(sh), Some(id), _) => (sh, id),
            (_, _, Some(d)) => s.project.sheets.iter().enumerate().find_map(|(i, sh)| sh.items.iter().find(|it| matches!(&it.kind, sch::Kind::Component(c) if sch::part_designator(c).eq_ignore_ascii_case(d))).map(|it| (i, it.id.0)))
                .ok_or_else(|| Error::Refused(format!("no component {d} on any sheet; name a unit as drawn, such as U1A")))?,
            _ => return Err(Error::Refused("name the component: `sheet` and `id`, or `designator` as drawn (\"U1A\")".into())),
        };
        let comp = s.project.sheets.get(sheet).and_then(|sh| sh.items.iter().find(|it| it.id.0 == id)).and_then(|it| match &it.kind { sch::Kind::Component(c) => Some(c.clone()), _ => None })
            .ok_or_else(|| Error::Refused(format!("no component with id {id} on sheet {sheet}")))?;
        let part = s.library.get(&comp.lib_ref).cloned().ok_or_else(|| Error::Refused(format!("{} came from library part `{}`, which no library has now; add that library to switch units", comp.designator, comp.lib_ref)))?;
        let units = part.unit_count();
        if units < 2 {
            return Err(Error::Refused(format!("{} ({}) has one unit only; Switch Part is for multi-unit parts such as a dual op-amp", comp.designator, part.id)));
        }
        let cur = comp.part.clamp(1, units);
        let to = match &a.unit {
            None => cur % units + 1,
            Some(Value::String(w)) if w.eq_ignore_ascii_case("next") => cur % units + 1,
            Some(Value::String(w)) if w.eq_ignore_ascii_case("previous") || w.eq_ignore_ascii_case("prev") => (cur + units - 2) % units + 1,
            Some(u) => match u.as_u64().and_then(|n| u32::try_from(n).ok()).or_else(|| u.as_str().and_then(|t| t.trim().parse().ok())) {
                Some(n) if (1..=units).contains(&n) => n,
                _ => return Err(Error::Refused(format!("`unit` is 1 to {units}, \"next\" or \"previous\", not {u}"))),
            },
        };
        if to == cur {
            return Ok(json!({"sheet": sheet, "id": id, "unit": to, "designator": sch::part_designator(&comp), "unchanged": true}));
        }
        // A placed twin already showing that unit takes this one's.
        let twin = s.project.sheets.iter().enumerate().find_map(|(i, sh)| {
            sh.items.iter().find(|it| it.id.0 != id && matches!(&it.kind, sch::Kind::Component(c) if c.designator == comp.designator && c.lib_ref == comp.lib_ref && c.part == to)).map(|it| (i, it.id.0))
        });
        if twin.is_some() && comp.designator.ends_with('?') {
            return Err(Error::Refused(format!("annotate {} before swapping its unnumbered units", comp.designator)));
        }
        let set = |s: &mut Session, sheet: usize, id: u64, u: u32| {
            if let Some(sch::Kind::Component(c)) = s.project.sheets[sheet].items.iter_mut().find(|it| it.id.0 == id).map(|it| &mut it.kind) {
                c.part = u;
                c.part_count = units;
                c.symbol = part.unit(u);
            }
        };
        set(s, sheet, id, to);
        let mut out = json!({"sheet": sheet, "id": id, "unit": to, "designator": sch::part_designator(&sch::Component { part: to, part_count: units, ..comp.clone() })});
        if let Some((ts, tid)) = twin {
            set(s, ts, tid, cur);
            out["swapped_with"] = json!({"sheet": ts, "id": tid, "unit": cur});
        }
        Ok(out)
    });

cmd!(INSPECT_PINS, "inspect.pins", "Pins", "The wire-end points of a component's schematic pins.", edits: false, effect: Reads,
    example: json!({"designator": "R1"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { designator: String }
        let a: A = params("inspect.pins", v)?;
        for (si, sheet) in s.project.sheets.iter().enumerate() {
            for item in &sheet.items {
                if let sch::Kind::Component(c) = &item.kind && c.designator == a.designator {
                    return Ok(json!({"sheet": si, "id": item.id.0, "pins": c.symbol.pins.iter().map(|p| json!({"pin": p.number, "name": p.name, "at": c.placement.apply(p.hot())})).collect::<Vec<_>>()}));
                }
            }
        }
        Err(Error::Refused(format!("no component {}", a.designator)))
    });

#[derive(Deserialize)]
#[serde(untagged)]
enum End {
    Pin(String),
    At(P),
}

cmd!(SCH_CONNECT, "sch.connect", "Connect", "Wire one pin (\"R1.2\") to another pin or a point, horizontal first then vertical (or `vertical_first`). The route never touches another pin, wire, label or symbol body: it detours on the 100 mil grid, or refuses and says what is in the way.", edits: true,
    example: json!({"from": "R1.2", "to": "D1.2"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { from: String, to: End, #[serde(default)] vertical_first: bool }
        let a: A = params("sch.connect", v)?;
        let (sheet, p) = sch_pin(s, &a.from)?;
        let to_name = match &a.to { End::Pin(r) => r.clone(), End::At(_) => "that point".into() };
        let q = match a.to {
            End::Pin(r) => {
                let (sq, q) = sch_pin(s, &r)?;
                if sq != sheet {
                    return Err(Error::Refused(format!("{} and {r} are on different sheets: use net labels or ports", a.from)));
                }
                q
            }
            End::At(q) => q.pt(),
        };
        if q == p {
            return Err(Error::Refused("those ends are the same point".into()));
        }
        let points = super::sch_route::route(&super::sch_route::Obstacles::of(&s.project.sheets[sheet]), p, q, a.vertical_first, (&a.from, &to_name))?;
        push_sch(s, sheet, sch::Kind::Wire { points, style: Default::default() })
    });

cmd!(DESIGN_NETLIST, "design.netlist", "Netlist", "The schematic's nets and the pins on each.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("design.netlist", v)?;
        Ok(serde_json::to_value(coppercraft_connect::netlist(&s.project)).expect("netlists serialize"))
    });

/// Around the pads and tracks of a footprint; just its origin when it has none.
fn footprint_bbox(f: &pcb::Footprint) -> Rect {
    let r: Rect = f.items.iter().flat_map(|i| match &i.kind {
        pcb::Kind::Pad(p) => vec![p.at - pt(p.size.x / 2, p.size.y / 2), p.at + pt(p.size.x / 2, p.size.y / 2)],
        pcb::Kind::Track { a, b, .. } => vec![*a, *b],
        _ => vec![],
    }).collect();
    if r.is_empty() { Rect::new(pt(0, 0), pt(0, 0)) } else { r }
}


fn board_bbox(b: &pcb::Board) -> Rect {
    b.outline.iter().flat_map(|e| match e {
        pcb::Edge::Line { a, b } => vec![*a, *b],
        pcb::Edge::Arc { arc } => { let r = arc.bbox(); vec![r.min, r.max] }
    }).collect()
}

/// Is this a part that belongs to the board alone? Its Type is Graphical or Mechanical, which are
/// never kept in step with the schematic, so an update that finds no schematic part leaves it.
fn only_on_board(c: &pcb::Component) -> bool {
    c.kind().is_some_and(|k| !k.on_board())
}

/// Is `on` the net KiCad gives another pad of the unconnected pin whose net is `net`:
/// `unconnected-(D8-Pad5)_1`?
fn twin_of(on: &str, net: &str) -> bool {
    net.starts_with("unconnected-(") && on.strip_prefix(net).and_then(|r| r.strip_prefix('_')).is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// Give a footprint its schematic part's Type (Net Tie, Jumper, ...), kept as the `ComponentKind`
/// parameter and dropped for a Standard part; returns 1 when it changed. The board check reads it
/// to let the copper inside a net tie join its nets.
fn follow_kind(kind: sch::PartType, board: &mut Vec<Param>) -> usize {
    let name = coppercraft_model::pcb::COMPONENT_KIND;
    let want = (kind != sch::PartType::Standard).then(|| kind.label());
    if coppercraft_model::param(board, name) == want {
        return 0;
    }
    board.retain(|p| !p.name.eq_ignore_ascii_case(name));
    if let Some(v) = want {
        board.push(Param { name: name.into(), value: v.into() });
    }
    1
}

cmd!(PCB_UPDATE, "pcb.update_from_schematic", "Update PCB Document", "Bring the board in line with the schematic: give parts replaced with sch.component.replace their new footprint where they stand (`swapped_footprints`), add missing footprints (packed in rows to the right of the board, one block per sheet, their origins on `grid`, default 0.5 mm), remove ones no longer in the schematic (not those whose Type on the board is Graphical or Mechanical, such as a logo or a mounting hole), and set every pad's net. A part renamed, re-annotated or swapped with another on the schematic keeps its footprint, place, side, lock and routing and takes the new name (`renamed`). Refused, naming both, while two parts have one designator. When all of a net's pads go to one other net (a renamed net), its tracks, vias and pours go too (`copper_moved`), and so do the board's own net classes, differential pairs and InNet rule scopes that name it (`constraints_renamed`). A net the schematic does not have and nothing on the board uses any more, such as the old name of a renamed one, is taken off the board (`nets_removed`). What it cannot place, when pads split between nets or join a net in use, is named in `warnings`, and so are classes, pairs and rules that miss another net after a rename: the old name when other parts are on it, or a new channel's, and so are placed parts whose footprint is not the schematic's, and symbol pins with no pad of the same number on the board, which stay unconnected, blankets that cover no net, and nets that left a class or a pair because their blanket does not cover them now. A sheet that several sheet symbols open, or a `Repeat(Name, First, Last)` symbol repeats, gives one set of parts for each use, called R1.1, R1.2 and so on; parts that change name when a sheet symbol is added or removed are in `renamed` too. Parts with no footprint, or with one that no library has, are not added and are listed in `no_footprint`, and `no_footprint_fix` says how to choose one (a choose-later generic part needs its package and pinout chosen with sch.component.set_package first); one that is on the board already is kept, with a warning. `needs_footprint` gives each with its value, pin count and how many library footprints fit: fabrication files and vcs.release wait until that list is empty. Parts marked with sch.component.not_on_board (Type Graphical or Mechanical) are not added either, and are listed in `not_on_board`. A part whose Type is not Standard gives its footprint a `ComponentKind` parameter (Net Tie, Jumper, ...); pcb.drc lets the copper inside a Net Tie footprint join the nets on its pads. The board of an imported Altium design keeps Altium's names for its nets, when the schematic gives the net that name too (another of its labels, `SPI0.SCK` for a harness signal, `MIDB` for `MID` in channel B, other capital letters): only a net renamed on the schematic is renamed. Unnumbered parts (`R?`) of an imported Altium schematic that are not on its board stay off it, with a warning; any other has to be numbered first. With `preview` true nothing is changed: `changes` lists every change (`id`, `kind`, `object`, `from`, `to`, the ids it `needs`, and a `problem` when it cannot be made). `leave_out` takes ids from that list, or a `kind` for all of that kind, and makes the rest; what needs a change left out is left out too, and `left_out` lists all of them. Afterwards the designator of a newly added part that lies on another part or on pads is moved to a clear spot beside its own part, keeping its size and reading direction, unless it was placed by hand; one with no clear spot stays where it is.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, grid: Option<Len>, #[serde(flatten)] eco: super::eco::Options }
        let a: A = params("pcb.update_from_schematic", v)?;
        let grid = super::align::grid(a.grid, mm(0.5))?;
        let of = super::eco::Of { direction: Direction::ToBoard, board: a.board };
        super::eco::run(s, &a.eco, of, |s, gate| {
            // For the list of what changed: a pointer, not a copy.
            let old = s.project.boards.get(a.board).cloned();
            let (mut out, drawn, blankets) = update_board(s, a.board, grid, gate)?;
            if let Some(old) = old {
                let new = board_mut(s, a.board)?;
                super::eco::settle(&old, new, &drawn, &mut out, gate);
                let lost = super::blanket::no_longer_covered(&old, new, &blankets, &drawn);
                if let Some(w) = out["warnings"].as_array_mut() { w.extend(lost.into_iter().map(Value::from)) }
            }
            Ok(out)
        })
    });

/// Update PCB: every change that `gate` lets through. Also gives the names of the schematic's nets,
/// and its blankets.
fn update_board(s: &mut Session, board: usize, grid: Coord, gate: &mut super::eco::Gate) -> Result<(Value, HashSet<String>, Vec<super::blanket::Plan>)> {
    let (project, spare) = super::channels::numbered(&s.project, board)?;
    // One of each part for each channel its sheet is used in, in sheet then designator order.
    let design = coppercraft_connect::channels::expand(&project);
    super::channels::sound(&design)?;
    super::channels::distinct(&design)?;
    let netlist = coppercraft_connect::netlist_of(&design);
    let blankets = super::blanket::plan_blankets(&design.project, &netlist);
    let uncovered = super::blanket::all_on_no_net(&project, &netlist);
    let wants = super::channels::wanted(&design);
    let keys = coppercraft_connect::channels::part_keys(&design);
    let pins = super::choosefp::pin_numbers(&design.project);
    drop(design);
    // A part with no footprint (a net tie, a drawing symbol, an imported part), or whose
    // footprint is in no library, has nothing to put on the board; it is listed in the answer
    // instead. One that is on the board already stays there. A part marked as not on the board
    // is not added either.
    let lands = super::needs::Lands::new(s);
    let found: Vec<Option<&coppercraft_parts::Part>> = wants.iter().map(|w| {
        let on = s.project.boards.get(board).is_some_and(|b| b.components.iter().any(|c| c.designator == w.part.designator));
        if on { lands.library(&w.part) } else { lands.of(&w.part) }
    }).collect();
    let parts: Vec<coppercraft_parts::Part> = wants.iter().zip(&found).map(|(w, p)| p.or_else(|| s.library.get(&w.part.lib_ref)).cloned().unwrap_or_default()).collect();
    let bare: HashSet<String> = wants.iter().zip(&found).filter(|(_, p)| p.is_none()).map(|(w, _)| w.part.designator.clone()).collect();
    let no_footprint: Vec<String> = wants.iter().filter(|w| w.part.attrs.kind.on_board() && bare.contains(&w.part.designator) && !lands.placed(board, &w.part)).map(|w| w.part.designator.clone()).collect();
    let sheet_of: Vec<(usize, usize)> = wants.iter().map(|w| w.block).collect();
    let (wanted, no_comment): (Vec<sch::Component>, Vec<Option<String>>) = wants.iter().map(|w| super::channels::with_shown_comment(&w.part)).unzip();
    // A chosen footprint is never quietly swapped for the part's own. A part whose footprint is
    // nowhere to be found is left off, and the change order says why.
    let why = |c: &sch::Component| match super::choosefp::chosen_id(c) {
        Some(id) if s.footprint_source(id).is_none() => Some(format!("{}: its footprint was chosen from library part `{id}`, which is not in the library; add the library that has it (library.add), or choose another footprint (sch.tools.footprint_manager.set)", c.designator)),
        Some(_) => None,
        None if let Some(name) = lands.same_name(c) => Some(format!("{}: its footprint {name} is not in this project, and the built-in {name} may have other pads", c.designator)),
        // Nothing for a board: a cable or a note drawn as a part.
        None if c.footprints.is_empty() && c.symbol.pins.is_empty() => None,
        None => match s.library.get(&c.lib_ref) {
            None => Some(format!("{}: part `{}` is not in the library", c.designator, c.lib_ref)),
            Some(own) if own.symbol_only() => None,
            Some(_) => Some(format!("{}: footprint {} is in no library; add the library that has it (library.add), or choose another (sch.tools.footprint_manager.set)", c.designator, c.footprints.join(", "))),
        },
    };
    let lost: Vec<(&sch::Component, String)> = wanted.iter().filter(|c| c.attrs.kind.on_board() && bare.contains(&c.designator)).filter_map(|c| Some((c, why(c)?))).collect();
    let mut more_warnings: Vec<String> = lost.iter().filter(|(c, _)| super::choosefp::chosen_id(c).is_some()).map(|(_, w)| w.clone()).collect();
    more_warnings.extend(uncovered);
    more_warnings.extend(super::needs::same_names(s, board, &lands, &wanted));
    if spare > 0 {
        more_warnings.push(format!("{spare} parts of the Altium sheets have no number and are not on the board, so they stay off it: number them (sch.tools.annotate) to add them"));
    }
    let mut unread: Vec<String> = wanted.iter().zip(no_comment).filter(|(c, _)| c.attrs.kind.on_board()).filter_map(|(c, named)| Some(format!("{} ({})", c.designator, named?))).collect();
    unread.dedup();
    if !unread.is_empty() {
        let more = unread.len().saturating_sub(10);
        unread.truncate(10);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        more_warnings.push(format!("the comment of {}{more} names a parameter that the part does not have, so the board keeps the comment it has: add the parameter to the schematic part, or give the part another Comment (sch.set_param)", unread.join(", ")));
    }
    // Footprint names that several footprints with different pads have.
    let names: std::collections::HashSet<String> = parts.iter().map(|p: &coppercraft_parts::Part| p.footprint.name.to_lowercase()).collect();
    let twins: std::collections::HashSet<String> = super::footprint::by_name(s, |n| names.contains(n)).into_iter().filter(|(_, v)| super::footprint::by_pads(v).len() > 1).map(|(n, _)| n).collect();
    let ids: Vec<coppercraft_model::Id> = wanted.iter().map(|_| s.project.new_id()).collect();
    let sheet_ids = super::channels::sheet_ids(&s.project);
    let b = board_mut(s, board)?;
    let (renames, gone) = super::channels::follow(b, &wants, &keys);
    super::channels::known(b, &wants, &gone, &sheet_ids)?;
    let mut pads_were = super::netedit::pad_nets(b);
    // The parts left on the board although the schematic lost them wait in `held`.
    let (mut removed, mut held) = (vec![], vec![]);
    b.components.retain(|c| {
        let keep = !gone.contains(&c.id) && (only_on_board(c) || wanted.iter().any(|w| w.designator == c.designator));
        if !keep && gate.may(Eco::RemoveComponent, &c.designator) { removed.push(c.designator.clone()) } else if !keep { held.push(c.clone()) }
        keep
    });
    for (c, why) in lost {
        if b.components.iter().any(|k| k.designator == c.designator) { continue }
        gate.problem(Eco::AddComponent, &c.designator, super::eco::describe(&c.params, c.footprints.first().map_or("", String::as_str)), why);
    }
    // Parts replaced on the schematic (sch.component.replace) take their new footprint where
    // they stand, now that each part on the board has its name on the sheet.
    let swapped = super::replace::swap_footprints(s, board, gate)?;
    let b = board_mut(s, board)?;
    if !swapped.is_empty() {
        super::netedit::repad(b, &mut pads_were);
    }
    // Only a part not yet on the board needs a footprint, and so its STEP model read and embedded.
    let missing: Vec<bool> = wanted.iter().map(|w| !b.components.iter().any(|k| k.designator == w.designator) && gate.may(Eco::AddComponent, &w.designator)).collect();
    let footprints: Vec<Option<pcb::Footprint>> = parts.iter().zip(&wanted).zip(missing).map(|((part, w), missing)| (missing && w.attrs.kind.on_board() && !bare.contains(&w.designator)).then(|| {
        let (mut fp, warning) = super::part_3d::footprint_with_model(s, part);
        s.project.own_items(&mut fp);
        more_warnings.extend(warning);
        fp
    })).collect();
    let b = board_mut(s, board)?;
    // A net that only parts kept off the board are on (the two ends of a drawn jumper) is no use there.
    let off: HashSet<&str> = wanted.iter().filter(|w| (!w.attrs.kind.on_board() || w.footprints.is_empty() && bare.contains(&w.designator)) && !b.components.iter().any(|c| c.designator == w.designator)).map(|w| w.designator.as_str()).collect();
    // Nor is one that only pins without a pad are on, of parts already there.
    let missed: Vec<&coppercraft_connect::Net> = netlist.nets.iter().filter(|n| b.net(&n.name).is_none()).collect();
    let no_pad = super::channels::pins_without_pads(b, &wanted);
    let idle = |p: &coppercraft_connect::PinRef| off.contains(p.designator.as_str()) || no_pad.contains(&(p.designator.as_str(), p.pin.as_str()));
    for n in missed {
        if !n.pins.iter().all(idle) && gate.may(Eco::AddNet, &n.name) { b.nets.push(pcb::Net { name: n.name.clone() }) }
    }
    // The schematic's own classes and pairs come back below, with its names; what is left
    // until then is the board's, and follows the pads.
    super::blanket::drop_schematic_constraints(b);
    // A placed part keeps its footprint, so say when the schematic's part has another one now.
    for (w, part) in wanted.iter().zip(&parts).filter(|(w, _)| !bare.contains(&w.designator)) {
        if gate.left(Eco::ChangeFootprint, &w.designator) { continue }
        let fp = &part.footprint;
        let Some(c) = b.components.iter().find(|c| c.designator == w.designator) else { continue };
        let on = &c.footprint.name;
        if !on.is_empty() && *on != fp.name && !w.footprints.contains(on) {
            more_warnings.push(format!("{} has footprint {on} on the board but {} in the schematic, and the update leaves placed footprints alone: use pcb.component.set {{\"designator\": \"{}\", \"footprint\": \"{}\"}} to change the board, or sch.update_from_pcb to keep the board's", w.designator, fp.name, w.designator, part.id));
        }
        // A replaced part is only swapped by footprint name (replace::swap_footprints), so old pads
        // can stay under the new part's name. Said on every run, as long as they differ.
        if *on == fp.name && super::replace::waiting(w).is_some() && super::libsync::pads_differ(b, c, part) {
            let on_board = if board == 0 { String::new() } else { format!("\"board\": {board}, ") };
            more_warnings.push(format!("{}: its pads on the board differ from the footprint of library part {} (it was replaced, and the footprint name alone does not show which pads the board has, or they were edited on the board): to take the library's pads, losing any board edits to them, use pcb.component.set {{{on_board}\"designator\": \"{}\", \"footprint\": \"{}\"}}", w.designator, part.id, w.designator, part.id));
        } else if twins.contains(&fp.name.to_lowercase()) && on.eq_ignore_ascii_case(&fp.name) && super::libsync::pads_differ(b, c, part) {
            let on_board = if board == 0 { String::new() } else { format!("\"board\": {board}, ") };
            more_warnings.push(format!("{0} has footprint {on} on the board, but not with the pads that library part {1} has under that name, and the update leaves placed footprints alone: use pcb.component.set {{{on_board}\"designator\": \"{0}\", \"footprint\": \"{1}\"}} to change the board, or sch.update_from_pcb to keep the board's", w.designator, part.id));
        }
    }
    let kept: Vec<&str> = no_footprint.iter().map(String::as_str).filter(|d| b.components.iter().any(|c| c.designator == *d)).collect();
    if !kept.is_empty() {
        more_warnings.push(format!("in the library there is no footprint now for {}: what is on the board was kept where it is; give the library part a footprint, or delete it from the board if it does not belong there", kept.join(", ")));
    }
    // New footprints go to the right of the board (and of parts already parked there), packed
    // in rows no wider than the board, one block per sheet, as Altium's component rooms do.
    let area = board_bbox(b);
    let reach = |c: &pcb::Component| { let r = footprint_bbox(&c.footprint); c.placement.at.x + [r.min.x, r.max.x, r.min.y, r.max.y].iter().map(|v| v.abs()).max().unwrap_or(0) };
    let right = b.components.iter().chain(&held).map(|c| reach(c)).chain((!area.is_empty()).then_some(area.max.x)).max();
    let x0 = right.map_or(0, |r| r + mm(5.0));
    let wrap = if area.is_empty() { mm(40.0) } else { area.width().max(mm(30.0)) };
    let (mut x, mut y, mut row_h, mut block) = (x0, if area.is_empty() { 0 } else { area.max.y }, 0, None);
    let mut added = vec![];
    for ((((c, fp), id), sheet), want) in wanted.iter().zip(footprints).zip(ids).zip(sheet_of).zip(&wants) {
        let Some(mut fp) = fp else { continue };
        if b.components.iter().any(|k| k.designator == c.designator) { continue }
        if let Err(e) = super::stackup::onto_board(&mut fp, b) {
            gate.fail(Eco::AddComponent, &c.designator, super::eco::describe(&c.params, &fp.name), Error::Refused(format!("{}: {e}", c.designator)))?;
            continue;
        }
        coppercraft_parts::label::name_texts(&mut fp, &c.designator, &Default::default());
        let bb = footprint_bbox(&fp);
        let new_block = block.is_some_and(|b| b != sheet);
        if new_block || (x > x0 && x + bb.width() > x0 + wrap) {
            (x, y, row_h) = (x0, y - row_h - mm(if new_block { 5.0 } else { 2.0 }), 0);
        }
        block = Some(sheet);
        // The origin goes on the grid, right and down, so the gaps only grow.
        let at = pt(-(bb.min.x - x).div_euclid(grid) * grid, (y - bb.max.y).div_euclid(grid) * grid);
        x = at.x + bb.max.x + mm(2.0);
        row_h = row_h.max(y - at.y - bb.min.y);
        let params = c.params.clone();
        b.components.push(pcb::Component { part: Default::default(), id, origin: None, designator: c.designator.clone(), placement: coppercraft_model::geom::BoardPlacement { at, rotation: 0.0, mirror: false }, footprint: fp, params, unique_id: if want.channel { want.link.clone() } else { String::new() }, locked: false }.into());
        added.push(c.designator.clone());
    }
    // Each part says which schematic part it is, whatever either is called later.
    for k in 0..b.components.len() {
        let c = &b.components[k];
        if let Some(key) = keys.get(&c.designator).filter(|key| **key != c.part) {
            b.components[k].part = key.clone();
        }
    }
    // Parameters follow the schematic part (as Altium's ECO does); ones set only on the PCB stay.
    let mut params_changed = 0;
    for comp in &mut b.components {
        let Some(w) = wanted.iter().find(|w| w.designator == comp.designator) else { continue };
        params_changed += coppercraft_model::params::follow(&w.params, &mut comp.params) + follow_kind(w.attrs.kind, &mut comp.params);
    }
    // What only the board says about ordering and fitting is kept (an imported board may have
    // its own), but the BOM uses it, so say so: it may be left from a part since replaced.
    let mut only_board = vec![];
    for comp in &b.components {
        let Some(w) = wanted.iter().find(|w| w.designator == comp.designator) else { continue };
        only_board.extend(coppercraft_outjob::only_on_board(&comp.params, w).into_iter().map(|(n, v)| format!("{}: {n} {v}", comp.designator)));
    }
    if !only_board.is_empty() {
        let more = only_board.len().saturating_sub(10);
        only_board.truncate(10);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        more_warnings.push(format!("{}{more}: on the board but not on the schematic, and the BOM will use what the board has; set the parameter on the schematic part (sch.set_param, empty to clear it)", only_board.join(", ")));
    }
    let mut changed = 0;
    for comp in &mut b.components {
        // What stands on the board only (a mounting hole, a logo) has the nets the board gave it.
        if only_on_board(comp) && !wanted.iter().any(|w| w.designator == comp.designator) { continue }
        let of = comp.footprint.pins_of_pads(pins.get(&comp.designator).into_iter().flatten().map(String::as_str));
        // Work out the new nets first, so a component whose pads keep theirs is not copied.
        let want: Vec<(usize, Option<pcb::NetId>)> = comp.footprint.items.iter().enumerate().filter_map(|(k, item)| {
            let pcb::Kind::Pad(pad) = &item.kind else { return None };
            let name = netlist.net_of(&comp.designator, of.get(pad.name.as_str()).copied().unwrap_or(&pad.name));
            if name.is_some_and(|n| pad.net.and_then(|on| b.nets.get(on.0 as usize)).is_some_and(|on| twin_of(&on.name, n))) { return None }
            let net = name.and_then(|n| b.nets.iter().position(|x| x.name == n)).map(|i| pcb::NetId(i as u32));
            ((pad.net != net || item.net != net) && (pad.net.or(item.net) == net || gate.may(Eco::ChangePadNet, &format!("{}.{}", comp.designator, pad.name)))).then_some((k, net))
        }).collect();
        changed += want.len();
        for (k, net) in want {
            let item = &mut comp.footprint.items[k];
            if let pcb::Kind::Pad(pad) = &mut item.kind {
                pad.net = net;
            }
            item.net = net;
        }
    }
    b.components.append(&mut held);
    let mut followed = super::netedit::follow_pads(b, &pads_were);
    super::blanket::update_schematic_constraints(b, &netlist, &blankets);
    more_warnings.append(&mut followed.warnings);
    // Parts whose sheet was there once and is in several channels now (R1 to R1.1, a level
    // deeper), and the parts added beside each.
    let drawn: HashMap<&str, &str> = wants.iter().map(|w| (w.part.designator.as_str(), w.drawn.as_str())).collect();
    let deeper = renames.iter().filter(|(from, to)| to.matches('.').count() > from.matches('.').count());
    let same: BTreeMap<&str, Vec<&str>> = deeper.map(|(_, to)| (to.as_str(), added.iter().map(String::as_str).filter(|d| drawn.get(d) == drawn.get(to.as_str())).collect())).collect();
    // The other drawn parts with new channels: the parts there before, and the new ones.
    let mut more: BTreeMap<&str, (Vec<&str>, Vec<&str>)> = BTreeMap::new();
    let new: HashSet<&str> = added.iter().map(String::as_str).collect();
    for w in wants.iter().filter(|w| w.channel) {
        let (before, after) = more.entry(&w.drawn).or_default();
        let d = w.part.designator.as_str();
        if new.contains(d) { after.push(d) } else { before.push(d) }
    }
    for d in same.keys().filter_map(|d| drawn.get(d)) { more.remove(d); }
    let more: Vec<_> = more.into_values().filter(|(before, after)| before.len() > 1 && !after.is_empty()).collect();
    more_warnings.extend(super::netedit::left_out(b, &pads_were, &followed, &same, &more));
    let super::netedit::Followed { copper_moved, constraints_renamed, .. } = followed;
    more_warnings.extend(wanted.iter().zip(&parts).filter(|(w, _)| !bare.contains(&w.designator)).filter_map(|(w, part)| super::choosefp::pins_off_board(s, board, w, part, pins.get(&w.designator)?)));
    super::choosefp::swapped_pins(s, board, &swapped, &pins, gate);
    super::replace::settle(s, board, &swapped);
    more_warnings.extend(super::libupdate::chosen_changed(s, board));
    more_warnings.extend(super::libupdate::copies_not_given(s, board, None));
    let b = board_mut(s, board)?;
    let new_parts: Vec<_> = b.components.iter().filter(|c| added.contains(&c.designator)).map(|c| c.id).collect();
    super::silk::clear_crowded(b, &new_parts);
    let mut out = json!({"added": added, "removed": removed, "pads_changed": changed, "params_changed": params_changed, "nets": netlist.nets.len(), "warnings": netlist.warnings, "no_footprint": no_footprint});
    if let Some(first) = wants.iter().map(|w| &w.part).find(|c| no_footprint.contains(&c.designator)) {
        out["no_footprint_fix"] = json!(format!("{}; or, if it does not belong on the board, {}", super::choosefp::choose_footprint(s, first), super::needs::mark(&super::channels::drawn(&s.project, &first.designator))));
    }
    let needs = super::needs::needs(s);
    if !needs.is_empty() {
        out["needs_footprint"] = json!(needs);
    }
    let off: Vec<&str> = wanted.iter().filter(|w| !w.attrs.kind.on_board()).map(|w| w.designator.as_str()).filter(|d| !s.project.boards[board].components.iter().any(|c| c.designator == *d)).collect();
    if !off.is_empty() {
        out["not_on_board"] = json!(off);
    }
    if !swapped.is_empty() {
        out["swapped_footprints"] = json!(swapped);
    }
    if !renames.is_empty() {
        out["renamed"] = json!(renames.iter().map(|(from, to)| json!({"from": from, "to": to})).collect::<Vec<_>>());
    }
    if !copper_moved.is_empty() {
        out["copper_moved"] = json!(copper_moved);
    }
    if !constraints_renamed.is_empty() {
        out["constraints_renamed"] = json!(constraints_renamed.iter().map(|(from, to, on)| json!({"from": from, "to": to, "in": on})).collect::<Vec<_>>());
    }
    if !more_warnings.is_empty() && let Some(w) = out["warnings"].as_array_mut() { w.extend(more_warnings.into_iter().map(Value::from)) }
    Ok((out, netlist.nets.into_iter().map(|n| n.name).collect(), blankets))
}

cmd!(PCB_OUTLINE_RECT, "pcb.outline.rect", "Board Shape: Rectangle", "Make the board outline a rectangle from corner `a` to corner `b`, with optional rounded corners.", edits: true,
    example: json!({"board": 0, "a": [0, 0], "b": ["30mm", "20mm"], "corner_radius": "1mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, a: P, b: P, corner_radius: Option<Len> }
        let a: A = params("pcb.outline.rect", v)?;
        let r = Rect::new(a.a.pt(), a.b.pt());
        let rad: Coord = a.corner_radius.map(|l| l.0).unwrap_or(0);
        if rad < 0 {
            return Err(Error::Refused("corner_radius cannot be negative (use 0, or leave it out, for sharp corners)".into()));
        }
        if r.width() <= 2 * rad || r.height() <= 2 * rad || r.width() == 0 {
            return Err(Error::Refused("that rectangle is too small".into()));
        }
        let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
        let mut e = vec![];
        let corners = [(pt(x1 - rad, y0 + rad), 270.0), (pt(x1 - rad, y1 - rad), 0.0), (pt(x0 + rad, y1 - rad), 90.0), (pt(x0 + rad, y0 + rad), 180.0)];
        let sides = [(pt(x0 + rad, y0), pt(x1 - rad, y0)), (pt(x1, y0 + rad), pt(x1, y1 - rad)), (pt(x1 - rad, y1), pt(x0 + rad, y1)), (pt(x0, y1 - rad), pt(x0, y0 + rad))];
        for i in 0..4 {
            e.push(pcb::Edge::Line { a: sides[i].0, b: sides[i].1 });
            if rad > 0 {
                let (c, start) = corners[i];
                e.push(pcb::Edge::Arc { arc: coppercraft_model::geom::Arc { centre: c, radius: rad, start, sweep: 90.0 } });
            }
        }
        board_mut(s, a.board)?.outline = e;
        Ok(json!({"edges": 4 + if rad > 0 { 4 } else { 0 }}))
    });

/// A pad's board position, layer and net, by "R1.2".
pub(crate) fn board_pad(b: &pcb::Board, r: &str) -> Result<(Point, pcb::Layer, Option<pcb::NetId>)> {
    let (des, num) = pin_ref(r)?;
    let c = &b.components[super::channels::part_index(b, des, num)?];
    let pad = c.footprint.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(p) if p.name == num => Some(p), _ => None }).ok_or_else(|| Error::Refused(format!("{des} has no pad {num} (pads go by number, not signal name: inspect.pins lists both)")))?;
    Ok((c.placement.apply(pad.at), c.board_layer(pad.layer, b.stack.copper_count()), pad.net))
}

cmd!(EXPORT_GERBERS, "export.gerbers", "Gerber Files", "Write Gerber X2 layers, Excellon drill files and a job file for a board into `dir`. A relative `dir` is taken from the project's folder (or the working folder when unsaved). Every mechanical layer with objects on it gets its own file, but for the assembly (13), board-edge (14) and courtyard (15, 16) layers a fab does not build (16 is written when the board has its own objects on it, not only bottom-side parts' courtyards); `mechanical` lists the layer numbers to plot instead (`[]` for none). Blind and buried vias are not in the PTH file: each pair of layers they join has its own plated drill file (`<board>-L1-L2.drl`); tell the fab, as not every process offers them. Coordinates are relative to the board's user origin (Edit > Origin > Set); `absolute: true` writes them from the board's absolute zero, and pick and place and the test point report then need `absolute: true` as well. Refused while a polygon pour is out of date (repour first). Refused when the Altium import could not hold a pad, via or hole of the board (pcb.drc lists them as import_loss), as the copper or holes would be wrong: make the files in Altium from the original project, or give `export_anyway: true` to write them as they are, with those in `warnings`. `warnings` first names any short circuits and then any open nets on the board: the files are still made. `list` gives each file written with its size and whether it replaces one in `dir`, and with `preview: true` nothing is written and `dir` is not made. `removed` lists old files from an earlier CopperCraft export that this run no longer writes, which are moved to the Trash (with `preview: true`, they stay and `removed` lists what would go).", edits: false, effect: Files,
    example: json!({"board": 0, "dir": "gerbers"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, dir: std::path::PathBuf, #[serde(default)] stem: String, #[serde(default)] mechanical: Option<Vec<u8>>, #[serde(default)] absolute: bool, #[serde(default)] export_anyway: bool, #[serde(default)] preview: bool }
        let a: A = params("export.gerbers", v)?;
        super::needs::ready(s)?;
        s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        // A panel's Gerbers cover every copy of its embedded boards.
        let flat = coppercraft_model::panel::flatten(&s.project, a.board).map_err(Error::Refused)?;
        let b = &flat;
        if b.outline.is_empty() {
            return Err(Error::Refused("the board has no outline (Design > Board Shape first)".into()));
        }
        if let Some(why) = coppercraft_pour::out_of_date(&s.project, a.board) {
            return Err(Error::Refused(why));
        }
        let dir = match (&s.path, a.dir.is_relative()) {
            (Some(p), true) => project_dir(p).join(&a.dir),
            _ => a.dir.clone(),
        };
        coppercraft_gerber::check_vias(b).map_err(Error::Refused)?;
        super::bom_checks::stop_copper(&b.not_held, a.export_anyway)?;
        let opts = coppercraft_gerber::Options { stem: a.stem, mechanical: a.mechanical, absolute: a.absolute, ..Default::default() };
        let (files, list, _) = super::staged::export(&dir, &[], a.preview, |out| {
            coppercraft_gerber::export(b, out, &opts).map_err(|e| format!("could not write Gerbers to {}: {e}", dir.display()))
        })?;
        let names: Vec<String> = files.iter().filter_map(|f| f.file_name()).map(|f| f.to_string_lossy().into_owned()).collect();
        let mut warnings = coppercraft_drc::fab_warnings(b);
        warnings.extend(coppercraft_gerber::silk_warnings(b, &opts));
        warnings.extend(coppercraft_gerber::fab_warnings(b));
        if a.absolute && let Some(o) = b.options.as_ref().map(|o| o.origin).filter(|o| (o.x, o.y) != (0, 0)) {
            warnings.push(format!("these files are measured from the board's absolute zero, but pick and place and test point files from its user origin ({:.3}, {:.3}) mm: pass \"absolute\": true to export.pick_and_place, reports.pick_place and reports.test_point_report as well, or leave it off here", coppercraft_model::geom::to_mm(o.x), coppercraft_model::geom::to_mm(o.y)));
        }
        let old = super::staged::stale(&dir, &names);
        let mut removed = vec![];
        for name in old {
            if a.preview {
                removed.push(name);
            } else {
                match (s.trash)(&dir.join(&name)) {
                    Ok(()) => removed.push(name),
                    Err(why) => warnings.push(format!("`{name}` is an old export file this run no longer writes, but it stayed in `{}`: {why}", dir.display())),
                }
            }
        }
        let mut out = json!({"dir": dir, "files": names, "removed": removed, "warnings": warnings, "list": list});
        if a.preview {
            out["preview"] = json!(true);
        }
        Ok(out)
    });

/// Keeps at most `limit` of the violations (0 keeps all), in their order. Each kind gets an equal
/// share, errors first, and what a small kind does not use goes to the others, so hundreds of one
/// kind cannot hide the rest. Returns the kept indices in `found`.
fn cap(found: &mut Vec<Value>, limit: usize) -> Vec<usize> {
    if limit == 0 || found.len() <= limit {
        return (0..found.len()).collect();
    }
    let mut kinds: Vec<(bool, &Value, Vec<usize>)> = vec![];
    for (i, v) in found.iter().enumerate() {
        match kinds.iter_mut().find(|k| *k.1 == v["kind"]) {
            Some(k) => k.2.push(i),
            None => kinds.push((v["severity"] == "warning", &v["kind"], vec![i])),
        }
    }
    kinds.sort_by_key(|k| k.0);
    let mut keep = vec![false; found.len()];
    let mut left = limit;
    for round in 0.. {
        for k in &kinds {
            if left > 0 && let Some(&i) = k.2.get(round) {
                keep[i] = true;
                left -= 1;
            }
        }
        if left == 0 {
            break;
        }
    }
    let kept: Vec<usize> = keep.iter().enumerate().filter_map(|(i, &k)| k.then_some(i)).collect();
    let mut keep = keep.into_iter();
    found.retain(|_| keep.next() == Some(true));
    kept
}

/// Every DRC check of `b` (a board of `p`, or its flattened panel), with Altium's Component
/// Clearance in 3D: the bodies the 3D view shows (STEP models where a part has one) against each
/// other and the board edge. What the board's waivers accept is set apart.
pub(crate) fn drc(p: &coppercraft_model::Project, b: &coppercraft_model::pcb::Board) -> super::drc_waive::Found {
    let mut found = coppercraft_drc::check(b);
    use coppercraft_3d::clearance::{Exact, SlabKind, slabs};
    use coppercraft_drc::{BodyKind, BodyShape};
    let models = coppercraft_models::StepModels::new(p);
    let kind = |k| match k {
        SlabKind::Body => BodyKind::Body,
        SlabKind::MadeUp => BodyKind::MadeUp,
        SlabKind::Leads => BodyKind::Leads,
        SlabKind::Box => BodyKind::Box,
    };
    let bodies: Vec<BodyShape> = slabs(b, &models).into_iter().map(|x| BodyShape { component: x.component, hull: x.hull, z: x.z, kind: kind(x.kind) }).collect();
    let exact = Exact::new(b, &models);
    let which = |(c, k): (usize, BodyKind)| (c, match k {
        BodyKind::Body => SlabKind::Body,
        BodyKind::MadeUp => SlabKind::MadeUp,
        BodyKind::Leads => SlabKind::Leads,
        BodyKind::Box => SlabKind::Box,
    });
    coppercraft_drc::body_clearance(b, &bodies, &|i, j, reach, up| exact.distance(which(i), which(j), reach, up), &mut found);
    let by_box = coppercraft_drc::judged_by_box(b, &bodies).into_iter().map(|i| b.components[i].designator.clone()).collect();
    super::drc_waive::Found { by_box, ..super::drc_waive::split(b, found) }
}

cmd!(PCB_DRC, "pcb.drc", "Design Rule Check", "Check a board for clearance, shorts, width, hole, annular ring, board edge clearance, component clearance (courtyards compared as their closed loops, a loop inside another a hole, overlapping loops one area, or a box when any courtyard line is open, and the 3D bodies against each other and the board edge; on an Altium board whose rule tests 3D bodies, a part with a height but no body counts as a box round its footprint, and `judged_by_box` counts and names those) and unrouted nets (also vias of a net that reach none of its pads, and pieces of a pour that keeps its islands and touch no copper of their net: turn island removal on or connect them). It also reports a split plane on an internal plane whose outline partly overlaps another split of a different net: move one outline so the two do not cross. `count` and `errors` are always the true totals and `kinds` counts each kind. Only `limit` violations are listed (default: the board's Board Options, 500; 0 lists all): then `capped` is true, `shown` says how many are listed and `message` says so. With `areas: true`, each listed violation that has one also gives `area`: closed outlines of the place at fault in nanometres. Returns the violations, among them one `pour_out_of_date` warning per pour whose fill no longer matches the copper around it (DRC never repours; `stale_pours` lists their ids for pcb.pour.repour; `stale_note` says so whenever a pour of the board, or of a board on the panel, is out of date, also when the rules do not report it: connections through such a pour are not checked) and one `pour_blocked` warning per pour that can never fill because pours of other nets above it cover all of it (pcb.pour.unblock fixes the order). Violations accepted with pcb.drc.waive are not counted: they are under `waived` with their `reason`, and `lapsed_waivers` lists waivers whose violation is gone or has changed. `rules` lists the enabled rules the check ran and `rules_checked` is how many there are: rules switched off, rules that check nothing such as `DRCCHECK` FALSE or via templates, and kinds DRC does not read are left out.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, limit: Option<usize>, #[serde(default)] areas: bool }
        let a: A = params("pcb.drc", v)?;
        Ok(json!(drc_result(s, a.board, a.limit, a.areas)?))
    });

/// What `pcb.drc` says about a board.
#[derive(serde::Serialize)]
pub(super) struct DrcResult {
    /// All violations and, of them, the errors: true totals, whatever is listed.
    pub count: usize,
    pub errors: usize,
    shown: usize,
    capped: bool,
    kinds: serde_json::Map<String, Value>,
    violations: Vec<Value>,
    stale_pours: Vec<u64>,
    /// Said whenever a pour is out of date, whatever the rules say: the old copper counted as connected.
    #[serde(skip_serializing_if = "Option::is_none")]
    stale_note: Option<String>,
    rules: Vec<Value>,
    /// How many enabled rules the check ran: the length of `rules`.
    rules_checked: usize,
    waived: Vec<Value>,
    lapsed_waivers: Vec<coppercraft_model::pcb::DrcWaiver>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    judged_by_box: Option<Value>,
}

/// Run DRC on board `board`, listing `limit` violations (the board's own limit when None, all when 0).
pub(super) fn drc_result(s: &Session, board: usize, limit: Option<usize>, areas: bool) -> Result<DrcResult> {
    s.project.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", board)))?;
    // On a panel: every copy, against its neighbours and the rails.
    let flat = super::pour::flat_for_checks(&s.project, board).map_err(Error::Refused)?;
    let b = &flat;
    let found = drc(&s.project, b);
    let errors = found.open.iter().filter(|x| x.kind.severity() == "error").count();
    let as_json = |x: &coppercraft_drc::Violation| {
        let mut j = json!(x);
        j["severity"] = json!(x.kind.severity());
        j["objects"] = json!(x.items.iter().map(|r| coppercraft_drc::names::describe(b, r)).collect::<Vec<_>>());
        j
    };
    let mut violations: Vec<Value> = found.open.iter().map(as_json).collect();
    let mut sources: Vec<Option<&coppercraft_drc::Violation>> = found.open.iter().map(Some).collect();
    let waived: Vec<Value> = found.waived.iter().map(|(x, reason)| {
        let mut j = as_json(x);
        j["reason"] = json!(reason);
        j
    }).collect();
    // DRC never pours: a pour whose stored input hash no longer matches is one violation,
    // from the board's UnpouredPolygon rule when it has one (which may allow it), else here.
    let stale = super::pour::stale(s, board);
    if !s.project.boards[board].rules.iter().any(|r| r.kind() == coppercraft_model::pcb::RuleKind::ModifiedPolygon) {
        violations.extend(super::pour::stale_violations(s, board, &stale));
    }
    let stale_note = super::pour::stale_note(&s.project, board, stale.len());
    violations.extend(super::pour_manage::blocked_violations(&s.project.boards[board]));
    sources.resize(violations.len(), None);
    // The rules this run checked (defaults stand in for kinds the board has no rule of), so a
    // pass can say what it passed.
    let rules: Vec<Value> = coppercraft_drc::evaluated_rules(b).iter().map(|(k, name)| json!({"name": name, "kind": coppercraft_drc::violation_kind(k).map_or_else(|| json!(k.name()), |v| json!(v))})).collect();
    let rules_checked = coppercraft_drc::checked_rule_count(b);
    let count = violations.len();
    let mut kinds = serde_json::Map::new();
    for x in &violations {
        let n = kinds.entry(x["kind"].as_str().unwrap_or("?")).or_insert(json!(0));
        *n = json!(n.as_u64().unwrap_or(0) + 1);
    }
    let limit = limit.unwrap_or_else(|| s.project.boards[board].options.as_ref().and_then(|o| o.max_violations).unwrap_or(coppercraft_model::pcb::DEFAULT_MAX_VIOLATIONS));
    let kept = cap(&mut violations, limit);
    if areas {
        let areas = coppercraft_drc::Areas::new(b);
        for (x, &i) in violations.iter_mut().zip(&kept) {
            let Some(v) = sources.get(i).and_then(|s| *s) else { continue };
            let area = areas.of(v);
            if !area.is_empty() {
                x["area"] = json!(area.iter().map(|poly| poly.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>()).collect::<Vec<_>>());
            }
        }
    }
    let shown = violations.len();
    let message = (shown < count).then(|| format!("showing {shown} of {count} violations; this list is not complete: pass \"limit\": 0 for all"));
    let judged_by_box = (!found.by_box.is_empty()).then(|| {
        let n = found.by_box.len();
        json!({"count": n, "parts": found.by_box.iter().take(20).collect::<Vec<_>>(), "message": format!("{n} part(s) have a height but no 3D body, so component clearance took a box round the footprint for them, as Altium does: a part wider than its footprint can touch a neighbour unseen. Give the part a 3D body (part.body.add), or look at those parts yourself")})
    });
    Ok(DrcResult { count, errors, shown, capped: shown < count, kinds, violations, stale_pours: stale, stale_note, rules, rules_checked, waived, lapsed_waivers: found.lapsed, message, judged_by_box })
}

cmd!(OUTJOB_RUN, "outjob.run", "Run Export Set", "Run an Export Set (`job`: a .ccoutjob or Altium .OutJob file; default: Gerbers, drill, job file, readme and fab drawing PDF zipped; BOM, pick-and-place and assembly drawing PDF; schematic PDF) for a board into `dir` (default: the project's Project Outputs folder). `only` runs one container or output by name (a name the job has not got is refused, naming the ones it has). A relative path is taken from the project's folder. Nothing is written when a BOM, pick and place, assembly drawing or IPC-2581 output has errors in the `problems` of reports.bill_of_materials (a part deleted from the schematic, a value that is not the part number's, an alternate with another footprint), or a Gerber, drill or IPC-2581 output is of a board with a pad, via or hole that the Altium import could not hold (pcb.drc lists them as import_loss), so its copper or holes would be wrong; `export_anyway: true` writes them as they are, with the errors in `warnings`. `warnings` first names any short circuits and then any open nets on the boards whose Gerber, drill or IPC-2581 files are made: the files are still made.", edits: false, effect: Files,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, dir: Option<std::path::PathBuf>, job: Option<std::path::PathBuf>, only: Option<String>, #[serde(default)] export_anyway: bool }
        let a: A = params("outjob.run", v)?;
        let base = s.path.as_deref().map(project_dir);
        let rel = |p: &std::path::Path| match (&base, p.is_relative()) { (Some(b), true) => b.join(p), _ => p.to_path_buf() };
        let dir = match (a.dir, &base) {
            (Some(d), _) => rel(&d),
            (None, Some(b)) => b.join("Project Outputs"),
            (None, None) => return Err(Error::Refused("the project is not saved, so it has no Project Outputs folder: save it first (project.save), or give `dir`".into())),
        };
        let mut warnings = vec![];
        // Output files are named after the project (an unnamed one takes its file's name), and
        // PDF title blocks show the revision from version control.
        let project = &super::pdf::document_project(s);
        let job = match &a.job {
            None => coppercraft_outjob::OutJob::default_fab(&project.name),
            Some(p) => {
                let (job, w) = coppercraft_outjob::OutJob::read(&rel(p)).map_err(Error::Refused)?;
                warnings = w;
                job
            }
        };
        let only = a.only.as_deref();
        coppercraft_outjob::variants_exist(&job, project, only).map_err(|e| Error::Refused(e.to_string()))?;
        let chosen = |c: &coppercraft_outjob::Container, o: &coppercraft_outjob::Output| o.enabled && only.is_none_or(|n| c.name.eq_ignore_ascii_case(n) || o.name.eq_ignore_ascii_case(n));
        if job.containers.iter().any(|c| c.outputs.iter().any(|o| chosen(c, o) && ["Fabrication", "Assembly"].contains(&o.kind.category()))) {
            super::needs::ready(s)?;
        }
        // The check reports need the engine's checks: make them first.
        let checks_only = if job.stop_on_validation_errors && job.containers.iter().any(|c| {
            c.outputs.iter().any(|o| o.kind.category() != "Validation" && chosen(c, o))
        }) { None } else { only };
        let (reports, failed) = super::outjob_edit::check_reports(s, &job, a.board, checks_only)?;
        let made = |k: &coppercraft_outjob::Kind, variant: Option<&str>| reports.get(&(k.id(), variant.filter(|_| k.follows_variant()).map(str::to_string))).cloned();
        if job.stop_on_validation_errors && !failed.is_empty() {
            // Write the validation reports so the failures can be read, and nothing else.
            let mut checks = job.clone();
            for c in &mut checks.containers {
                if c.outputs.iter().any(|o| o.kind.category() != "Validation") {
                    // Preserve a previous release from a container that also holds production files.
                    c.folder.push_str("-validation");
                }
                c.outputs.retain(|o| o.kind.category() == "Validation"
                    && checks_only.is_none_or(|name| c.name.eq_ignore_ascii_case(name) || o.name.eq_ignore_ascii_case(name)));
            }
            let details = match coppercraft_outjob::run_with(&checks, project, a.board, &dir, None, &made, &coppercraft_drc::fab_warnings) {
                Ok(report) => {
                    let paths = report.outputs.iter().map(|o| o.path.display().to_string()).collect::<std::collections::BTreeSet<_>>();
                    format!(" (reports in {})", paths.into_iter().collect::<Vec<_>>().join(", "))
                }
                Err(error) => format!(" (could not write reports: {error})"),
            };
            return Err(Error::Refused(format!("validation failed, so no other outputs were made: {}{details}", failed.join("; "))));
        }
        let mut problems = vec![];
        for (board, variant) in coppercraft_outjob::bills(&job, project, a.board, only) {
            // A project with no board yet takes its BOM from the schematic, and a missing one is refused below.
            let flat = if project.boards.get(board).is_some() { &coppercraft_model::panel::flatten_project(project, board).map_err(Error::Refused)? } else { project };
            for f in super::bom_checks::findings(s, flat, flat.boards.get(board).map(|b| &**b), variant.as_deref())? {
                if !problems.contains(&f) {
                    problems.push(f);
                }
            }
        }
        super::bom_checks::stop_both(&coppercraft_outjob::not_held(&job, project, a.board, only), &problems, a.export_anyway)?;
        warnings.extend(problems.iter().map(coppercraft_outjob::Finding::text));
        let report = coppercraft_outjob::run_with(&job, project, a.board, &dir, a.only.as_deref(), &made, &coppercraft_drc::fab_warnings).map_err(|e| Error::Refused(e.to_string()))?;
        warnings.extend(report.warnings().map(String::from));
        if let Some(i) = warnings.iter().position(|w| w.split_once(' ').is_some_and(|(n, r)| n.parse::<usize>().is_ok() && r.starts_with("short circuit"))) {
            let w = warnings.remove(i);
            warnings.insert(0, w);
        }
        // The BOM and the assembly drawing find the same problems: say each once.
        let mut seen = std::collections::HashSet::new();
        warnings.retain(|w| seen.insert(w.clone()));
        let outputs: Vec<Value> = report.outputs.iter().map(|o| json!({"container": o.container, "output": o.output, "path": o.path, "files": o.files})).collect();
        Ok(json!({"outputs": outputs, "warnings": warnings}))
    });

/// The name output files carry: the project's, unless it is still "Untitled", then the saved
/// file's (or folder's) name, then the first board's.
pub(super) fn output_name(s: &crate::Session) -> String {
    let n = s.project.name.trim();
    if !n.is_empty() && !n.eq_ignore_ascii_case("untitled") {
        return n.to_string();
    }
    let from_path = s.path.as_deref().and_then(|p| if p.is_dir() { p.file_name() } else { p.file_stem() }).map(|x| x.to_string_lossy().into_owned());
    let from_board = s.project.boards.first().map(|b| b.name.trim().to_string());
    [from_path, from_board].into_iter().flatten().find(|x| !x.is_empty() && !x.eq_ignore_ascii_case("untitled")).unwrap_or_else(|| n.to_string())
}

/// The folder a project lives in: the path itself when it was opened as a folder, else the file's folder.
pub(super) fn project_dir(p: &std::path::Path) -> std::path::PathBuf {
    if p.is_dir() { p.to_path_buf() } else { p.parent().map(|d| d.to_path_buf()).unwrap_or_default() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_pad_on_a_net_the_board_does_not_have_is_put_right() {
        let mut s = crate::session();
        s.run("pcb.board.add", serde_json::json!({"name": "B"})).unwrap();
        s.run("sch.sheet.add", serde_json::json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", serde_json::json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.wire", serde_json::json!({"sheet": 0, "points": [["800mil", "1000mil"], ["600mil", "1000mil"]]})).unwrap();
        s.run("sch.place.net_label", serde_json::json!({"sheet": 0, "at": ["600mil", "1000mil"], "text": "VIN"})).unwrap();
        s.run("pcb.update_from_schematic", serde_json::json!({})).unwrap();
        let good = s.project.boards[0].components.clone();
        for item in &mut s.project.boards[0].components[0].footprint.items {
            if let pcb::Kind::Pad(pad) = &mut item.kind && pad.net.is_some() {
                (pad.net, item.net) = (Some(pcb::NetId(99_999)), Some(pcb::NetId(99_999)));
            }
        }
        assert!(s.project.boards[0].components != good);
        s.run("pcb.update_from_schematic", serde_json::json!({})).unwrap();
        assert!(s.project.boards[0].components == good);
    }

    #[test]
    fn a_rectangle_outline_refuses_a_negative_corner_radius() {
        let mut s = crate::session();
        s.run("pcb.board.add", serde_json::json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", serde_json::json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        let before = s.project.boards[0].outline.clone();
        let e = s.run("pcb.outline.rect", serde_json::json!({"a": [0, 0], "b": ["30mm", "20mm"], "corner_radius": "-1mm"})).unwrap_err().to_string();
        assert!(e.contains("negative") && e.contains("0"), "{e}");
        assert_eq!(s.project.boards[0].outline, before);
    }

    #[test]
    fn placing_a_locked_part_is_refused() {
        let mut s = crate::session();
        s.run("pcb.board.add", serde_json::json!({"name": "B"})).unwrap();
        s.run("sch.sheet.add", serde_json::json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", serde_json::json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.update_from_schematic", serde_json::json!({})).unwrap();
        let at = serde_json::json!({"board": 0, "designator": "R1", "at": ["5mm", "5mm"]});
        s.run("pcb.component.place", at.clone()).unwrap();
        s.run("pcb.component.set", serde_json::json!({"board": 0, "designator": "R1", "locked": true})).unwrap();
        // Where it already is is no move, so a script can run again.
        s.run("pcb.component.place", at).unwrap();
        for p in [serde_json::json!({"at": ["6mm", "5mm"]}), serde_json::json!({"at": ["5mm", "5mm"], "rotation": 90}), serde_json::json!({"at": ["5mm", "5mm"], "bottom": true})] {
            let mut q = serde_json::json!({"board": 0, "designator": "R1"});
            q.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
            let e = s.run("pcb.component.place", q).unwrap_err().to_string();
            assert!(e.contains("R1 is locked") && e.contains("pcb.unlock"), "{e}");
        }
    }

    use crate::Session;
    use coppercraft_model::pcb;

    #[test]
    fn usb_c_pins_go_by_contact_number_and_every_vbus_pin_connects() {
        use serde_json::json;
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "USB-C-16P", "at": ["3000mil", "3000mil"], "designator": "J1"})).unwrap();
        let e = s.run("sch.connect", json!({"from": "J1.VBUS", "to": ["1000mil", "3000mil"]})).unwrap_err().to_string();
        assert!(e.contains("J1.A4B9") && e.contains("J1.B4A9"), "{e}");
        let e = s.run("sch.place.no_erc", json!({"pin": "J1.D+"})).unwrap_err().to_string();
        assert!(e.contains("J1.A6, J1.B6"), "{e}");
        s.run("sch.connect", json!({"from": "J1.A4B9", "to": "J1.B4A9"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let b = &s.project.boards[0];
        let net = |n: &str| super::board_pad(b, &format!("J1.{n}")).unwrap().2;
        assert!(net("A4B9").is_some());
        assert_eq!(net("A4B9"), net("B4A9"));
    }

    /// A mechanical part can have a footprint with only text on it (#1089).
    #[test]
    fn update_pcb_parks_new_parts_beside_one_with_no_pads_or_tracks() {
        use serde_json::json;
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.project.boards[0].components[0].footprint.items.clear();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let at = s.project.boards[0].components.iter().find(|c| c.designator == "R2").unwrap().placement.at;
        let mm = coppercraft_model::geom::mm;
        assert!(at.x > mm(50.0) && at.x < mm(100.0) && at.y.abs() < mm(100.0), "{at:?}");
        assert_eq!(super::footprint_bbox(&pcb::Footprint::default()), coppercraft_model::geom::Rect::new(super::pt(0, 0), super::pt(0, 0)));
    }

    #[test]
    fn update_pcb_carries_a_net_tie_to_the_board() {
        let mut s = crate::session();
        s.run("sch.sheet.add", serde_json::json!({"name": "S"})).unwrap();
        let id = s.run("sch.place.part", serde_json::json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "NT1"})).unwrap()["id"].clone();
        s.run("pcb.board.add", serde_json::json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", serde_json::json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        let tie = |s: &Session| s.project.boards[0].components[0].is_net_tie();
        for (kind, want) in [("Net Tie", true), ("Net Tie (in BOM)", true), ("Jumper", false), ("Standard", false)] {
            s.run("sch.set_property", serde_json::json!({"sheet": 0, "id": id, "name": "type", "value": kind})).unwrap();
            s.run("pcb.update_from_schematic", serde_json::json!({})).unwrap();
            assert_eq!(tie(&s), want, "{kind}");
            let stored = coppercraft_model::param(&s.project.boards[0].components[0].params, pcb::COMPONENT_KIND);
            assert_eq!(stored, (kind != "Standard").then_some(kind));
        }
    }

    #[test]
    fn a_placed_unit_switches_to_the_next_and_swaps_with_its_twin() {
        use serde_json::json;
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let a = s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": ["1000mil", "1000mil"], "designator": "U1"})).unwrap();
        assert_eq!(a["unit"], 1);
        let part = s.library.get("OPAMP-DUAL-SOIC8").unwrap().clone();
        assert_eq!(super::next_unit(&s.project, &part, "U1"), Ok(2), "the next click puts down U1B");
        // Alone, U1A becomes U1B with unit B's pins, then wraps back.
        let r = s.run("sch.part.switch", json!({"designator": "U1A"})).unwrap();
        assert_eq!((r["unit"].as_u64(), r["designator"].as_str()), (Some(2), Some("U1B")), "{r}");
        let pins = |s: &Session| s.project.sch_components().next().unwrap().1.symbol.pins.iter().map(|p| p.number.clone()).collect::<Vec<_>>();
        assert!(pins(&s).contains(&"7".to_string()) && !pins(&s).contains(&"1".to_string()), "unit B's pins: {:?}", pins(&s));
        assert_eq!(s.run("sch.part.switch", json!({"designator": "U1B", "unit": "previous"})).unwrap()["designator"], "U1A");
        // With U1B placed too, switching U1A to B swaps the two.
        let b = s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": ["3000mil", "1000mil"], "designator": "U1"})).unwrap();
        assert_eq!(b["unit"], 2);
        assert!(super::next_unit(&s.project, &part, "U1").is_err(), "every unit of U1 is down");
        let r = s.run("sch.part.switch", json!({"sheet": 0, "id": a["id"], "unit": 2})).unwrap();
        assert_eq!(r["swapped_with"]["unit"], 1, "{r}");
        let mut units: Vec<(u64, u32)> = s.project.sheets[0].items.iter().filter_map(|i| match &i.kind { coppercraft_model::sch::Kind::Component(c) => Some((i.id.0, c.part)), _ => None }).collect();
        units.sort();
        assert_eq!(units, vec![(a["id"].as_u64().unwrap(), 2), (b["id"].as_u64().unwrap(), 1)]);
        // Refusals name the fix.
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["5000mil", "1000mil"], "designator": "R1"})).unwrap();
        assert!(s.run("sch.part.switch", json!({"designator": "R1"})).unwrap_err().to_string().contains("one unit only"));
        assert!(s.run("sch.part.switch", json!({"designator": "U1A", "unit": 3})).unwrap_err().to_string().contains("1 to 2"));
        assert!(s.run("sch.part.switch", json!({"designator": "U1A", "unit": 4294967297_u64})).unwrap_err().to_string().contains("1 to 2"));
        assert!(s.run("sch.part.switch", json!({"designator": "U9A"})).unwrap_err().to_string().contains("no component U9A"));
    }

    #[test]
    fn requires_annotation_to_swap_ambiguous_unnumbered_twins() {
        use serde_json::json;
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let place = |s: &mut Session, x| s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": [x, "1000mil"]})).unwrap();
        let first = place(&mut s, "1000mil");
        let second = place(&mut s, "3000mil");
        assert_eq!(first["unit"], 1);
        assert_eq!(second["unit"], 2);
        assert!(s.run("sch.part.switch", json!({"sheet": 0, "id": first["id"], "unit": 2})).unwrap_err().to_string().contains("annotate"));
        let units: Vec<_> = s.project.sch_components().map(|(_, c)| c.part).collect();
        assert_eq!(units, [1, 2]);
    }

    /// An unnamed project's outputs take the name it was saved under, not "Untitled".
    #[test]
    fn outputs_of_an_untitled_project_use_its_file_name() {
        let dir = std::env::temp_dir().join(format!("coppercraft-untitled-{}", std::process::id()));
        let mut s = crate::session();
        assert_eq!(s.project.name, "Untitled");
        s.run("pcb.board.add", serde_json::json!({"name": "Main"})).unwrap();
        s.run("pcb.outline.rect", serde_json::json!({"a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
        s.run("project.save", serde_json::json!({"path": dir.join("rt.ccprj")})).unwrap();
        let r = s.run("outjob.run", serde_json::json!({"dir": "out"})).unwrap();
        let files: Vec<String> = r["outputs"].as_array().unwrap().iter().flat_map(|o| o["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_string())).collect();
        assert!(files.iter().any(|f| f.ends_with("rt-BOM.csv")) && files.iter().any(|f| f.ends_with("rt-PnP.csv")), "{files:?}");
        assert!(!files.iter().any(|f| f.contains("Untitled")), "{files:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Without `dir`, outputs go to the saved project's Project Outputs folder; an unsaved project
    /// is refused with the fix.
    #[test]
    fn outputs_default_to_the_project_outputs_folder() {
        let dir = std::env::temp_dir().join(format!("coppercraft-podefault-{}", std::process::id()));
        let mut s = crate::session();
        s.run("pcb.board.add", serde_json::json!({"name": "Main"})).unwrap();
        s.run("pcb.outline.rect", serde_json::json!({"a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
        let e = s.run("outjob.run", serde_json::json!({})).unwrap_err().to_string();
        assert!(e.contains("project.save") && e.contains("`dir`"), "{e}");
        s.run("project.save", serde_json::json!({"path": dir.join("po.ccprj")})).unwrap();
        let r = s.run("outjob.run", serde_json::json!({})).unwrap();
        let paths: Vec<&str> = r["outputs"].as_array().unwrap().iter().map(|o| o["path"].as_str().unwrap()).collect();
        assert!(!paths.is_empty() && paths.iter().all(|p| p.contains("Project Outputs")), "{paths:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// New parts land in a packed block to the right of the board, one block per sheet, not in
    /// one long row.
    #[test]
    fn new_parts_pack_beside_the_board_by_sheet() {
        use serde_json::json;
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "B"})).unwrap();
        for i in 0..12 {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{}mil", 500 + 600 * i), "1000mil"]})).unwrap();
        }
        for i in 0..3 {
            s.run("sch.place.part", json!({"sheet": 1, "part": "CAP-0603", "at": [format!("{}mil", 500 + 600 * i), "1000mil"]})).unwrap();
        }
        s.run("sch.tools.annotate", json!({})).unwrap();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let b = &s.project.boards[0];
        let at = |d: &str| b.components.iter().find(|c| c.designator == d).unwrap().placement.at;
        let boxes: Vec<(String, coppercraft_model::geom::Rect)> = b.components.iter().map(|c| {
            let r = super::footprint_bbox(&c.footprint);
            (c.designator.clone(), coppercraft_model::geom::Rect::new(c.placement.at + r.min, c.placement.at + r.max))
        }).collect();
        assert!(b.components.iter().all(|c| c.placement.at.x % 500_000 == 0 && c.placement.at.y % 500_000 == 0), "origins are parked on the 0.5 mm grid");
        for (d, r) in &boxes {
            assert!(r.min.x >= coppercraft_model::geom::mm(25.0), "{d} is not right of the board: {r:?}");
        }
        for (i, (d, r)) in boxes.iter().enumerate() {
            for (e, q) in &boxes[i + 1..] {
                assert!(r.max.x <= q.min.x || q.max.x <= r.min.x || r.max.y <= q.min.y || q.max.y <= r.min.y, "{d} overlaps {e}");
            }
        }
        let width = boxes.iter().map(|b| b.1.max.x).max().unwrap() - boxes.iter().map(|b| b.1.min.x).min().unwrap();
        assert!(width <= coppercraft_model::geom::mm(32.0), "rows wrap at the board's width (30 mm at least): {width}");
        assert!(at("R2").x < at("R10").x || at("R2").y > at("R10").y, "R2 comes before R10");
        let lowest_r = (1..=12).map(|i| at(&format!("R{i}")).y).min().unwrap();
        assert!((1..=3).all(|i| at(&format!("C{i}")).y < lowest_r), "sheet B's block is below sheet A's");
    }

    /// The example board builds from nothing, and every routed pad is on the right net.
    #[test]
    fn led_board_from_scratch() {
        let script: serde_json::Value = serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap();
        let mut s = crate::session();
        s.run_script(&script).unwrap();
        let n = coppercraft_connect::netlist(&s.project);
        let names: Vec<&str> = n.nets.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["GND", "NetD1_2", "VIN"], "{:#?}", n);
        assert_eq!(n.get("VIN").unwrap().pins.len(), 3);
        assert_eq!(n.get("GND").unwrap().pins.len(), 3);
        let b = &s.project.boards[0];
        assert_eq!(b.components.len(), 5, "four parts and the logo");
        for c in &b.components {
            for i in &c.footprint.items {
                if let pcb::Kind::Pad(p) = &i.kind {
                    assert_eq!(p.net.and_then(|x| b.net_name(x)), n.net_of(&c.designator, &p.name), "{}.{}", c.designator, p.name);
                }
            }
        }
        // Routing a pad to one on another net is refused and changes nothing.
        let before = s.project.clone();
        let err = s.run("pcb.route", serde_json::json!({"from": "R1.1", "to": "D1.1", "width": "0.2mm"})).unwrap_err().to_string();
        assert!(err.contains("VIN") && err.contains("GND"), "{err}");
        assert_eq!(s.project, before);
        // And it makes fab output.
        let files = coppercraft_gerber::render(&s.project.boards[0], &coppercraft_gerber::Options::default());
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.iter().any(|n| n.ends_with("F_Cu.gbr")) && names.iter().any(|n| n.ends_with(".drl")), "{names:?}");
    }

    #[test]
    fn a_caller_datasheet_is_not_overwritten_by_the_library_one() {
        use serde_json::json;
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let r = s.run("sch.place.part", json!({"sheet": 0, "part": "RP2040", "at": ["1000mil", "1000mil"], "params": [{"name": "Datasheet", "value": "mine.pdf"}]})).unwrap();
        let id = r["id"].as_u64().unwrap();
        let c = s.project.sheets[0].items.iter().find(|i| i.id == coppercraft_model::Id(id)).unwrap();
        let coppercraft_model::sch::Kind::Component(c) = &c.kind else { panic!("not a component") };
        let ds = c.params.iter().find(|p| p.name.eq_ignore_ascii_case("Datasheet")).map(|p| p.value.as_str());
        assert_eq!(ds, Some("mine.pdf"), "{:?}", c.params);
    }
}


fn has_datasheet(ps: &[Param]) -> bool {
    ps.iter().any(|p| p.name.eq_ignore_ascii_case("Datasheet") && !p.value.is_empty())
}

#[cfg(test)]
mod cap_tests {
    use super::*;

    #[test]
    fn a_capped_list_keeps_every_kind_and_the_true_totals() {
        let v = |kind: &str, severity: &str| json!({"kind": kind, "severity": severity});
        let mut found: Vec<Value> = (0..20).map(|_| v("short", "error")).collect();
        found.extend([v("silk_to_silk", "warning"), v("width", "error"), v("width", "error")]);
        let mut all = found.clone();
        cap(&mut all, 0);
        assert_eq!(all.len(), 23);
        cap(&mut found, 6);
        let n = |k: &str| found.iter().filter(|x| x["kind"] == k).count();
        assert_eq!((n("short"), n("width"), n("silk_to_silk")), (3, 2, 1));

        let mut s = crate::session();
        s.run("project.new", json!({"name": "t"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        for y in ["2mm", "4mm", "6mm"] {
            s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["2mm", y], ["8mm", y]], "width": "0.01mm"})).unwrap();
        }
        let full = s.run("pcb.drc", json!({"limit": 0})).unwrap();
        let count = full["count"].as_u64().unwrap();
        assert!(count >= 3 && full["capped"] == false && !full["message"].as_str().unwrap().contains("showing"), "{full}");
        s.run("pcb.board.options", json!({"max_violations": 2})).unwrap();
        let cut = s.run("pcb.drc", json!({})).unwrap();
        assert_eq!((cut["count"].as_u64(), &cut["errors"], cut["shown"].as_u64(), &cut["capped"]), (Some(count), &full["errors"], Some(2), &json!(true)));
        assert_eq!(cut["violations"].as_array().unwrap().len(), 2);
        assert_eq!(cut["kinds"], full["kinds"]);
        assert!(cut["message"].as_str().unwrap().contains(&format!("showing 2 of {count}")));
        let report = s.run("pcb.drc.report", json!({"path": std::env::temp_dir().join(format!("cc-cap-{}.html", std::process::id()))})).unwrap();
        assert_eq!(report["count"].as_u64(), Some(count));
        assert_eq!(report["rules"].as_array().unwrap().iter().map(|r| r["count"].as_u64().unwrap()).sum::<u64>(), count);
        std::fs::remove_file(report["path"].as_str().unwrap()).ok();
    }
}

#[cfg(test)]
mod area_tests {
    use super::*;

    #[test]
    fn pcb_drc_lists_an_area_only_when_asked() {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "t"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["2mm", "2mm"], ["8mm", "2mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["2mm", "2.3mm"], ["8mm", "2.3mm"]], "width": "0.2mm", "net": "B"})).unwrap();
        let clearance = |r: &Value| r["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "clearance").cloned().expect("a clearance violation");
        let plain = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert!(clearance(&plain).get("area").is_none());
        let with = s.run("pcb.drc", json!({"board": 0, "areas": true})).unwrap();
        let clr = clearance(&with);
        let area = clr["area"].as_array().unwrap();
        assert!(!area.is_empty());
        assert!(area[0].as_array().unwrap().len() > 2);
        assert!(area[0][0].is_array() && area[0][0].as_array().unwrap().len() == 2);
        // It can be waived as it came.
        s.run("pcb.drc.waive", json!({"board": 0, "violation": clr, "reason": "meant"})).unwrap();
    }
}
