//! Back annotation: Design > Update Schematics in Project. Changes made on the board (renamed
//! designators, swapped footprints, swapped pins) are carried back to the schematic, as Altium's
//! ECO from PCB to schematic does. Also the board-side pin swap itself.

use super::eco::{Change, Gate, Kind};
use super::{board_mut, edit_sch_parts};
use super::design::pin_ref;
use super::via_net::and_list;
use crate::{Command, Error, Result, Session, params};
use coppercraft_connect::channel_names::{is_channel_name, without_channel};
use coppercraft_model::{pcb, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_SWAP_PINS, &SCH_UPDATE_FROM_PCB, &PCB_COMPONENT_LINKS, &PCB_COMPONENT_LINK_SET]
}

cmd!(PCB_SWAP_PINS, "pcb.swap_pins", "Swap Pins", "Swap the nets of two pads of one board part (`pins`, as [\"U1.3\", \"U1.4\"]) to untangle routing, as a pin swap does. Only swap pins the part treats as equal (gate inputs, GPIOs). The schematic catches up with sch.update_from_pcb.", edits: true,
    example: json!({"board": 0, "pins": ["R1.1", "R1.2"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, pins: [String; 2] }
        let a: A = params("pcb.swap_pins", v)?;
        let ((d0, p0), (d1, p1)) = (pin_ref(&a.pins[0])?, pin_ref(&a.pins[1])?);
        if d0 != d1 {
            return Err(Error::Refused(format!("{} and {} are on different parts: a pin swap stays inside one part", a.pins[0], a.pins[1])));
        }
        if p0 == p1 {
            return Err(Error::Refused(format!("{} is the same pin twice", a.pins[0])));
        }
        let b = board_mut(s, a.board)?;
        let k = super::channels::part_index(b, d0, p0)?;
        let c = &mut *b.components[k];
        let net = |c: &pcb::Component, p: &str| c.footprint.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(pad) if pad.name == p => Some(pad.net.or(i.net)), _ => None });
        let (n0, n1) = (net(c, p0).ok_or_else(|| Error::Refused(format!("{d0} has no pad {p0}")))?, net(c, p1).ok_or_else(|| Error::Refused(format!("{d0} has no pad {p1}")))?);
        for item in &mut c.footprint.items {
            let pcb::Kind::Pad(pad) = &mut item.kind else { continue };
            let n = if pad.name == p0 { n1 } else if pad.name == p1 { n0 } else { continue };
            (pad.net, item.net) = (n, n);
        }
        let name = |n: Option<pcb::NetId>| n.and_then(|n| b.net_name(n)).unwrap_or("No Net").to_string();
        Ok(json!({"pins": a.pins, "nets": [name(n1), name(n0)]}))
    });

/// One line of the change order, as the answer shows it: also in words, by `action` and `detail`.
fn change(action: &str, detail: &str, c: &Change) -> Value {
    let mut v = json!(c);
    (v["action"], v["detail"]) = (json!(action), json!(detail));
    v
}

/// Each board pad's net name, by pad name.
fn pad_nets(b: &pcb::Board, c: &pcb::Component) -> BTreeMap<String, Option<String>> {
    c.footprint.items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) if !p.name.is_empty() => Some((p.name.clone(), p.net.or(i.net).and_then(|n| b.net_name(n)).map(str::to_string))),
        _ => None,
    }).collect()
}

/// Schematic parts once each, by designator: (designator, unique id, first footprint, whether it
/// is one channel's part). A channel's part has its channel link for a unique id.
fn sch_parts(s: &Session) -> Vec<(String, String, String, bool)> {
    super::channels::wanted(&coppercraft_connect::channels::parts(&s.project)).into_iter().map(|w| {
        let uid = if w.channel { w.link } else { w.part.unique_id };
        (w.part.designator, uid, w.part.footprints.first().cloned().unwrap_or_default(), w.channel)
    }).collect()
}

cmd!(PCB_COMPONENT_LINKS, "pcb.component_links", "Component Links", "List how each board part is tied to a schematic part, as the Component Links dialog does. A board part is linked to the schematic part with the same unique id, else with the same designator. `links` has one row per part: `designator`, `schematic` (the linked schematic designator or null), `link` (\"unique_id\", \"designator\" or null), `footprint`, `schematic_footprint` and `status` (\"linked\", \"board only\" or \"schematic only\"). Fix a row with pcb.component_link.set.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.component_links", v)?;
        let b = s.project.boards.get(a.board).ok_or_else(|| Error::Refused(format!("no board {} (add or open a board first)", a.board)))?;
        let parts = sch_parts(s);
        let mut used = vec![false; parts.len()];
        let mut links: Vec<Value> = vec![];
        for c in &b.components {
            let by_id = (!c.unique_id.is_empty()).then(|| parts.iter().position(|p| p.1 == c.unique_id)).flatten();
            let by_name = || parts.iter().position(|p| p.0 == c.designator && !p.0.ends_with('?'));
            let (hit, how) = match by_id {
                Some(i) => (Some(i), Some("unique_id")),
                None => {
                    let named = by_name();
                    (named, named.map(|_| "designator"))
                }
            };
            if let Some(i) = hit { used[i] = true }
            links.push(json!({"designator": c.designator, "component": c.id.0, "schematic": hit.map(|i| &parts[i].0), "link": how, "footprint": c.footprint.name,
                "schematic_footprint": hit.map(|i| &parts[i].2), "status": if hit.is_some() { "linked" } else { "board only" }}));
        }
        for p in parts.iter().zip(&used).filter(|(_, u)| !**u).map(|(p, _)| p) {
            links.push(json!({"designator": null, "component": null, "schematic": p.0, "link": null, "footprint": null, "schematic_footprint": p.2, "status": "schematic only"}));
        }
        let n = |st: &str| links.iter().filter(|l| l["status"] == st).count();
        Ok(json!({"board": a.board, "linked": n("linked"), "board_only": n("board only"), "schematic_only": n("schematic only"), "links": links}))
    });

cmd!(PCB_COMPONENT_LINK_SET, "pcb.component_link.set", "Link Component", "Tie board part `component` (a designator) to schematic part `schematic` (a designator) by giving them the same unique id, so Update PCB keeps them together even when their designators differ. Leave `schematic` out to remove the link. A schematic part without a unique id is given one.", edits: true,
    example: json!({"board": 0, "component": "R1", "schematic": "R1"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, component: String, schematic: Option<String> }
        let a: A = params("pcb.component_link.set", v)?;
        let Some(want) = a.schematic.as_deref() else {
            let c = board_mut(s, a.board)?.components.iter_mut().find(|c| c.designator == a.component).ok_or_else(|| Error::Refused(format!("no component {} on the board (update the PCB first)", a.component)))?;
            c.unique_id.clear();
            c.part.clear();
            return Ok(json!({"component": a.component, "schematic": null}));
        };
        if !board_mut(s, a.board)?.components.iter().any(|c| c.designator == a.component) {
            return Err(Error::Refused(format!("no component {} on the board (update the PCB first)", a.component)));
        }
        let Some(existing) = sch_parts(s).into_iter().find(|p| p.0 == want) else {
            return Err(super::channels::no_component(&s.project, want, &format!("no schematic component {want}: use a designator from pcb.component_links")));
        };
        let key = coppercraft_connect::channels::part_keys(&coppercraft_connect::channels::parts(&s.project)).remove(want).unwrap_or_default();
        if existing.3 {
            // The link names the channel, so only one board part can have it.
            for c in &mut board_mut(s, a.board)?.components {
                if c.designator == a.component { (c.unique_id, c.part) = (existing.1.clone(), key.clone()) } else if c.unique_id == existing.1 { c.unique_id.clear(); c.part.clear() }
            }
            return Ok(json!({"component": a.component, "schematic": want, "unique_id": existing.1}));
        }
        let uid = if existing.1.is_empty() { super::sch_audit::unique_letters(s.project.new_id().0) } else { existing.1 };
        edit_sch_parts(s, |c| c.designator == want && c.unique_id != uid, |c| c.unique_id = uid.clone());
        if let Some(c) = board_mut(s, a.board)?.components.iter_mut().find(|c| c.designator == a.component) { (c.unique_id, c.part) = (uid.clone(), key) }
        Ok(json!({"component": a.component, "schematic": want, "unique_id": uid}))
    });

/// Designators renamed on the board: each board part paired with its schematic part (by link,
/// else by designator, else by footprint and pad nets), as (schematic, board), including swaps and
/// chains. Parts of a repeated sheet go by their channel's name on both sides. A sheet that is
/// used once again has plain names, so a board part left from one of its channels (R1.2) is no new
/// name for R1.
pub(crate) fn board_renames(s: &Session, b: &pcb::Board) -> Vec<(String, String)> {
    let mut sch_parts: Vec<sch::Component> = vec![];
    let design = coppercraft_connect::channels::parts(&s.project);
    for (_, c) in design.project.sch_components() {
        if !sch_parts.iter().any(|p| p.designator == c.designator) {
            sch_parts.push(c.clone());
        }
    }
    let netlist = coppercraft_connect::netlist(&s.project);
    let keys = coppercraft_connect::channels::part_keys(&design);
    let channels = design.drawn_names();
    let mut paired: Vec<Option<usize>> = vec![None; b.components.len()];
    let mut taken = vec![false; sch_parts.len()];
    for (k, c) in b.components.iter().enumerate() {
        if c.unique_id.is_empty() {
            continue;
        }
        if let Some(i) = (0..sch_parts.len()).find(|&i| !taken[i] && sch_parts[i].unique_id == c.unique_id) {
            paired[k] = Some(i);
            taken[i] = true;
        }
    }
    for (k, c) in b.components.iter().enumerate() {
        if paired[k].is_some() || c.part.is_empty() {
            continue;
        }
        if let Some(i) = (0..sch_parts.len()).find(|&i| !taken[i] && keys.get(&sch_parts[i].designator) == Some(&c.part)) {
            paired[k] = Some(i);
            taken[i] = true;
        }
    }
    for (k, c) in b.components.iter().enumerate() {
        if paired[k].is_some() {
            continue;
        }
        if let Some(i) = (0..sch_parts.len()).find(|&i| !taken[i] && sch_parts[i].designator == c.designator) {
            paired[k] = Some(i);
            taken[i] = true;
        }
    }
    for (k, c) in b.components.iter().enumerate() {
        if paired[k].is_some() || sch_parts.iter().any(|p| p.designator == c.designator) {
            continue;
        }
        let nets = pad_nets(b, c);
        let same_nets = |p: &sch::Component| nets.iter().all(|(pad, n)| n.is_none() || netlist.net_of(&p.designator, pad) == n.as_deref());
        if let Some(i) = (0..sch_parts.len()).find(|&i| !taken[i] && sch_parts[i].footprints.first() == Some(&c.footprint.name) && nets.values().any(Option::is_some) && same_nets(&sch_parts[i])) {
            paired[k] = Some(i);
            taken[i] = true;
        }
    }
    let mut renames: Vec<(String, String)> = vec![];
    for (c, i) in b.components.iter().zip(&paired) {
        let Some(i) = *i else { continue };
        let from = &sch_parts[i].designator;
        let left_over = coppercraft_connect::channels::linked_item(&c.unique_id).is_some() && !channels.contains_key(from);
        let to = match &c.designator {
            d if left_over && is_channel_name(&s.project, from, d) => from.as_str(),
            d if left_over => without_channel(&s.project, d),
            d => d.as_str(),
        };
        if to != from {
            renames.push((from.clone(), to.to_string()));
        }
    }
    renames
}

cmd!(SCH_UPDATE_FROM_PCB, "sch.update_from_pcb", "Update Schematics in Project", "Carry board changes back to the schematic: designators renamed on the board (matched by schematic link, else by footprint and pad nets), footprints swapped on the board, and pins swapped on the board (pcb.swap_pins; the schematic symbol's pin numbers and names follow). `changes` lists each change; `warnings` lists pads whose net differs but have no pin to swap with (run Update PCB for those). With `preview` true nothing is changed. `leave_out` takes the `id` of changes in `changes`, or a `kind` for all of that kind (change_designator, change_footprint, swap_pins), and makes the rest; `left_out` lists the ones left out.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, #[serde(flatten)] eco: super::eco::Options }
        let a: A = params("sch.update_from_pcb", v)?;
        let of = super::eco::Of { direction: coppercraft_model::change_order::Direction::ToSchematic, board: a.board };
        super::eco::run(s, &a.eco, of, |s, gate| update_schematic(s, a.board, gate))
    });

/// One board part's pin swap: the part, the schematic pin number that each board pin replaces, and
/// each pin number's name and electrical type.
type PinSwap<'a> = (&'a pcb::Component, BTreeMap<String, String>, HashMap<String, (String, sch::PinType)>);

/// The symbol of the schematic part called `designator`: one part's pins, or the pins of every
/// unit of a multi-unit part (other parts that share the designator are left out).
fn sch_symbol(project: &coppercraft_model::Project, designator: &str) -> Option<sch::Symbol> {
    let mut units = project.sch_components().filter(|(_, sc)| sc.designator == designator);
    let (_, one) = units.next()?;
    let mut symbol = one.symbol.clone();
    let mut seen = vec![one.part];
    for (_, sc) in units.filter(|(_, sc)| one.part_count > 1 && sc.part_count > 1 && sc.lib_ref == one.lib_ref) {
        if seen.contains(&sc.part) { continue }
        seen.push(sc.part);
        symbol.pins.extend(sc.symbol.pins.iter().cloned());
    }
    Some(symbol)
}

/// Update Schematics: every change that `gate` lets through.
fn update_schematic(s: &mut Session, board: usize, gate: &mut Gate) -> Result<Value> {
    let b = s.project.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {board}")))?.clone();
    let mut changes: Vec<Value> = vec![];
    let mut add = |gate: &mut Gate, action: &str, detail: &str, c: Change| {
        changes.push(change(action, detail, &c));
        gate.changes.push(c);
    };
    let mut warnings: Vec<String> = vec![];

    // 1. Designators renamed on the board.
    let (renames, why) = super::channels::drawn_renames(s, board_renames(s, &b));
    warnings.extend(why);
    let renamed: HashMap<&str, &str> = renames.iter().map(|(o, n)| (o.as_str(), n.as_str())).collect();
    edit_sch_parts(s, |c| renamed.contains_key(c.designator.as_str()), |c| {
        if let Some(n) = renamed.get(c.designator.as_str()) {
            c.designator = n.to_string();
        }
    });
    // A name left out is given back at the end, so that the rest finds its part by one name.
    let mut back: HashMap<&str, &str> = HashMap::new();
    for (o, n) in &renames {
        if gate.may(Kind::ChangeDesignator, o) {
            add(gate, "Change Designator", &format!("{o} to {n}"), Change::new(Kind::ChangeDesignator, o, Some(o.clone()), Some(n.clone())));
        } else {
            back.insert(n, o);
        }
    }

    // The drawn part of each channel's part, and what the board has for it: a drawn part follows
    // the board only where all its channels agree.
    let design = coppercraft_connect::channels::parts(&s.project);
    let names = design.drawn_names();
    let compiled = design.project.into_owned();
    let drawn = |d: &str| names.get(d).cloned().unwrap_or_else(|| d.to_string());
    let mut channels: BTreeMap<String, Vec<&pcb::Component>> = BTreeMap::new();
    for c in &b.components {
        if let Some(d) = names.get(&c.designator) {
            channels.entry(d.clone()).or_default().push(c);
        }
    }
    let first = |c: &pcb::Component| names.get(&c.designator).is_none_or(|d| channels[d][0].id == c.id);

    // 2. Footprints swapped on the board. The sheet names one, and records the library part
    // it is from: others can have the same name and different pads.
    let names: std::collections::HashSet<String> = b.components.iter().map(|c| c.footprint.name.to_lowercase()).collect();
    let library: HashMap<String, Vec<coppercraft_parts::Part>> = super::footprint::by_name(s, |n| names.contains(n)).into_iter().map(|(n, v)| (n, v.into_iter().cloned().collect())).collect();
    for c in b.components.iter().filter(|c| first(c)) {
        let drawn = drawn(&c.designator);
        if let Some(other) = channels.get(&drawn).and_then(|all| all.iter().find(|o| o.footprint.name != c.footprint.name)) {
            warnings.push(format!("{} has footprint {} on the board but {} has {}: they are channels of one part, {drawn}, so give them the same footprint first", c.designator, c.footprint.name, other.designator, other.footprint.name));
            continue;
        }
        let all: Vec<&pcb::Component> = channels.get(&drawn).cloned().unwrap_or_else(|| vec![c]);
        let fits = |p: &coppercraft_parts::Part| all.iter().all(|c| !super::libsync::pads_differ(&b, c, p));
        let Some(sc) = s.project.sch_components().map(|(_, sc)| sc).find(|sc| sc.designator == drawn).cloned() else { continue };
        let own = s.library.get(&sc.lib_ref).cloned();
        let named = library.get(&c.footprint.name.to_lowercase()).map_or(&[][..], Vec::as_slice);
        let from = named.iter().find(|p| own.as_ref().is_some_and(|o| o.id == p.id) && fits(p)).or_else(|| named.iter().rev().find(|p| fits(p)));
        if sc.footprints.first() == Some(&c.footprint.name) {
            let Some(land) = super::choosefp::land(s, &sc).filter(|p| !fits(p)).cloned() else { continue };
            if let Some(from) = from {
                if !gate.may(Kind::ChangeFootprint, &drawn) { continue }
                edit_sch_parts(s, |sc| sc.designator == drawn, |sc| super::choosefp::record(sc, from, own.as_ref()));
                let name = &c.footprint.name;
                add(gate, "Change Footprint", &format!("{name} of {} to {name} of {}, which has other pads", land.id, from.id), Change::new(Kind::ChangeFootprint, drawn, Some(format!("{name} of {}", land.id)), Some(format!("{name} of {}", from.id))));
            } else if super::footprint::by_pads(&named.iter().collect::<Vec<_>>()).len() > 1 {
                warnings.push(format!("{} has footprint {} on the board, but with the pads of no library part (they were edited there, or its channels differ), so the schematic keeps the one of {}: pcb.tools.update_footprint_from_library {{\"board\": {}, \"designators\": [\"{}\"]}} gives the board that one", c.designator, c.footprint.name, land.id, board, c.designator));
            }
            continue;
        }
        if !gate.may(Kind::ChangeFootprint, &drawn) { continue }
        let mut was = None;
        edit_sch_parts(s, |sc| sc.designator == drawn && sc.footprints.first() != Some(&c.footprint.name), |sc| {
            was = was.take().or(sc.footprints.first().cloned());
            sc.footprints.retain(|f| *f != c.footprint.name);
            sc.footprints.insert(0, c.footprint.name.clone());
            if let Some(from) = from { super::choosefp::record(sc, from, own.as_ref()) }
        });
        if let Some(w) = was {
            add(gate, "Change Footprint", &format!("{w} to {}", c.footprint.name), Change::new(Kind::ChangeFootprint, drawn, Some(w), Some(c.footprint.name.clone())));
        }
    }

    // 3. Pins swapped on the board: pads whose net is another pad's schematic net. The pin
    // at the schematic spot of pin B takes on pin A's number and name when pad A carries
    // B's schematic net.
    let netlist = coppercraft_connect::netlist(&s.project);
    // A board net with a schematic net's name is that net. Otherwise the names differ
    // (Net<pin> names follow the first pin, which a rename changes), so the board net is read
    // as the schematic net most of its other pads are on.
    let mut members: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for c in &b.components {
        for (pad, n) in pad_nets(&b, c) {
            if let Some(n) = n {
                members.entry(n).or_default().push((c.designator.clone(), pad));
            }
        }
    }
    let as_sch = |n: Option<String>, skip: &str| -> Option<String> {
        if n.as_deref().is_some_and(|n| netlist.get(n).is_some()) {
            return n;
        }
        let mut votes: BTreeMap<&str, usize> = BTreeMap::new();
        for (d, p) in members.get(n.as_deref()?).into_iter().flatten().filter(|(d, _)| d != skip) {
            if let Some(x) = netlist.net_of(d, p) {
                *votes.entry(x).or_default() += 1;
            }
        }
        votes.into_iter().max_by_key(|v| v.1).map(|v| v.0.to_string()).or(n)
    };
    let mut swaps: Vec<PinSwap<'_>> = vec![];
    for c in &b.components {
        let Some(symbol) = sch_symbol(&compiled, &c.designator) else { continue };
        let off: Vec<(String, Option<String>, Option<String>)> = pad_nets(&b, c).into_iter().filter_map(|(pad, n)| {
            let n = as_sch(n, &c.designator);
            let want = netlist.net_of(&c.designator, &pad).map(str::to_string);
            (symbol.pins.iter().any(|p| p.number == pad) && want != n).then_some((pad, n, want))
        }).collect();
        // pin number at a schematic spot -> the pin that should be there instead
        let mut to: BTreeMap<String, String> = BTreeMap::new();
        for (pad, n, _) in &off {
            let unit = symbol.pins.iter().find(|p| p.number == *pad).map(|p| p.part);
            match off.iter().find(|(other, _, want)| want == n && n.is_some() && !to.contains_key(other) && symbol.pins.iter().find(|p| p.number == *other).map(|p| p.part) == unit) {
                Some((other, _, _)) => {
                    to.insert(other.clone(), pad.clone());
                }
                None => warnings.push(format!("{} is on {} on the board but {} in the schematic, and no pin of {} swaps with it: run Update PCB to bring the board in line", coppercraft_drc::names::pad_name(&c.designator, pad), n.as_deref().unwrap_or("no net"), off.iter().find(|o| o.0 == *pad).and_then(|o| o.2.as_deref()).unwrap_or("no net"), c.designator)),
            }
        }
        // Only whole swaps (every moved pin lands somewhere and is replaced).
        loop {
            let (keys, vals): (Vec<String>, Vec<String>) = to.iter().map(|(k, v)| (k.clone(), v.clone())).unzip();
            let n = to.len();
            to.retain(|from, v| vals.contains(from) && keys.contains(v));
            if to.len() == n {
                break;
            }
        }
        if to.is_empty() {
            continue;
        }
        let ident: HashMap<String, (String, sch::PinType)> = symbol.pins.iter().map(|p| (p.number.clone(), (p.name.clone(), p.electrical))).collect();
        swaps.push((c, to, ident));
    }
    for (c, to, ident) in &swaps {
        let drawn = drawn(&c.designator);
        if let Some(all) = channels.get(&drawn) {
            if !all.iter().all(|o| swaps.iter().any(|x| x.0.id == o.id && x.1 == *to)) {
                warnings.push(format!("{} has pins swapped on the board, but not every channel of {drawn} has the same swap: swap the same pins on {}, or run Update PCB to undo it", c.designator, all.iter().map(|o| o.designator.as_str()).filter(|d| *d != c.designator).collect::<Vec<_>>().join(", ")));
                continue;
            }
            if !first(c) {
                continue;
            }
        }
        let name = |n: &str| ident.get(n).map_or(String::new(), |i| i.0.clone());
        let mut to = to.clone();
        for ring in rings(&to) {
            let pins: Vec<String> = ring.iter().map(|p| format!("{drawn}.{p}")).collect();
            let object = and_list(&pins);
            if gate.may(Kind::SwapPins, &object) {
                let names = and_list(&ring.iter().map(|p| name(p)).collect::<Vec<_>>());
                add(gate, "Swap Pins", &names, Change::new(Kind::SwapPins, object, None, Some(names.clone())));
            } else {
                to.retain(|p, _| !ring.contains(p));
            }
        }
        let hit = |sc: &sch::Component| sc.designator == drawn && sc.symbol.pins.iter().any(|p| to.get(&p.number).is_some_and(|n| ident.contains_key(n)));
        edit_sch_parts(s, hit, |sc| {
            for p in &mut sc.symbol.pins {
                if let Some(new) = to.get(&p.number)
                    && let Some((name, ty)) = ident.get(new)
                {
                    (p.number, p.name, p.electrical) = (new.clone(), name.clone(), *ty);
                }
            }
        });
    }
    if !back.is_empty() {
        edit_sch_parts(s, |c| back.contains_key(c.designator.as_str()), |c| if let Some(o) = back.get(c.designator.as_str()) { c.designator = o.to_string() });
    }
    // A board saved before its parts had keys gets them, now that the names agree.
    if b.components.iter().any(|c| c.part.is_empty()) {
        let project = s.project.clone();
        coppercraft_connect::channels::key_board(&coppercraft_connect::channels::parts(&project), board_mut(s, board)?);
    }
    Ok(json!({"changes": changes, "warnings": warnings}))
}

/// The swaps in `to` (a pin, and the one that takes its place), each with its pins in turn.
fn rings(to: &BTreeMap<String, String>) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = vec![];
    for start in to.keys() {
        if out.iter().flatten().any(|p| p == start) { continue }
        let mut ring = vec![start.clone()];
        while let Some(next) = to.get(&ring[ring.len() - 1]).filter(|n| !ring.contains(n)) { ring.push(next.clone()) }
        out.push(ring);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn updating_symbols_does_not_silently_undo_a_back_annotated_pin_swap() {
        let mut s = session();
        s.run("pcb.swap_pins", json!({"pins": ["R1.1", "R1.2"]})).unwrap();
        s.run("sch.update_from_pcb", json!({})).unwrap();
        let swapped = sch_part(&s, "R1").unwrap().symbol;
        let p = s.run("library.update_symbols", json!({"designators": ["R1"]})).unwrap();
        assert_eq!(p["changes"][0]["pins_swapped"], json!(["1", "2"]), "{p}");
        let e = s.run("library.update_symbols", json!({"apply": true})).unwrap_err().to_string();
        assert!(e.contains("R1 has pins 1, 2"), "{e}");
        assert_eq!(sch_part(&s, "R1").unwrap().symbol, swapped);
        s.run("library.update_symbols", json!({"apply": true, "allow_pin_changes": true})).unwrap();
        assert_ne!(sch_part(&s, "R1").unwrap().symbol, swapped);
    }

    use crate::Session;
    use coppercraft_model::{Project, pcb, sch};
    use serde_json::json;

    fn session() -> Session {
        let mut s = crate::session_with(Project::new("t"));
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (d, x) in [("R1", 1000), ("R2", 2000)] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), "1000mil"], "designator": d})).unwrap();
        }
        s.run("sch.connect", json!({"from": "R1.2", "to": "R2.1"})).unwrap();
        // Pin ends: R1 at 800 and 1200 mil, R2 at 1800 and 2200 mil.
        for (t, x) in [("A", 800), ("M", 1800), ("B", 2200)] {
            s.run("sch.place.net_label", json!({"sheet": 0, "at": [format!("{x}mil"), "1000mil"], "text": t})).unwrap();
        }
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s
    }

    fn sch_part(s: &Session, d: &str) -> Option<sch::Component> {
        s.project.sch_components().find(|(_, c)| c.designator == d).map(|(_, c)| c.clone())
    }

    #[test]
    fn component_links_list_and_relink_by_unique_id() {
        let mut s = session();
        let r = s.run("pcb.component_links", json!({})).unwrap();
        assert_eq!((r["linked"].clone(), r["board_only"].clone(), r["schematic_only"].clone()), (json!(2), json!(0), json!(0)), "{r}");
        // Rename R2 on the board only: it is now board only, and R2 is schematic only.
        s.project.boards[0].components.iter_mut().find(|c| c.designator == "R2").unwrap().designator = "R7".into();
        let r = s.run("pcb.component_links", json!({})).unwrap();
        assert_eq!((r["linked"].clone(), r["board_only"].clone(), r["schematic_only"].clone()), (json!(1), json!(1), json!(1)), "{r}");
        s.run("pcb.component_link.set", json!({"component": "R7", "schematic": "R2"})).unwrap();
        let r = s.run("pcb.component_links", json!({})).unwrap();
        assert_eq!((r["linked"].clone(), r["board_only"].clone()), (json!(2), json!(0)), "{r}");
        assert!(r["links"].as_array().unwrap().iter().any(|l| l["designator"] == "R7" && l["link"] == "unique_id"), "{r}");
        s.run("pcb.component_link.set", json!({"component": "R7"})).unwrap();
        assert_eq!(s.run("pcb.component_links", json!({})).unwrap()["board_only"], json!(1));
        assert!(s.run("pcb.component_link.set", json!({"component": "R9", "schematic": "R1"})).is_err());
    }

    #[test]
    fn board_changes_go_back_to_the_schematic() {
        let mut s = session();
        // Nothing to do on a board that matches.
        let r = s.run("sch.update_from_pcb", json!({})).unwrap();
        assert_eq!(r["changes"], json!([]), "{r}");
        // Rename R2 on the board only (as an import or a board-side annotate would).
        s.project.boards[0].components.iter_mut().find(|c| c.designator == "R2").unwrap().designator = "R7".into();
        // Swap R1's pads and its footprint on the board.
        s.run("pcb.swap_pins", json!({"pins": ["R1.1", "R1.2"]})).unwrap();
        let fp = s.library.get("RES-0805").unwrap().footprint.name.clone();
        s.run("pcb.component.set", json!({"designator": "R1", "footprint": "RES-0805"})).unwrap();
        let r = s.run("sch.update_from_pcb", json!({})).unwrap();
        let actions: Vec<&str> = r["changes"].as_array().unwrap().iter().map(|c| c["action"].as_str().unwrap()).collect();
        assert_eq!(actions, ["Change Designator", "Change Footprint", "Swap Pins"], "{r}");
        assert!(sch_part(&s, "R2").is_none() && sch_part(&s, "R7").is_some());
        assert_eq!(sch_part(&s, "R1").unwrap().footprints[0], fp);
        // The schematic now has the board's nets: R1.1 on R7's net, R1.2 on A.
        let n = coppercraft_connect::netlist(&s.project);
        assert_eq!(n.net_of("R1", "2"), Some("A"));
        assert_eq!(n.net_of("R1", "1"), n.net_of("R7", "1"));
        let b = &s.project.boards[0];
        let pad = |d: &str, p: &str| b.components.iter().find(|c| c.designator == d).unwrap().footprint.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(x) if x.name == p => x.net.and_then(|n| b.net_name(n)).map(str::to_string), _ => None });
        assert_eq!((pad("R1", "2").as_deref(), pad("R7", "2").as_deref(), n.net_of("R7", "2")), (Some("A"), Some("B"), Some("B")));
        assert_eq!(pad("R1", "1"), pad("R7", "1"));
        // And again is a no-op.
        assert_eq!(s.run("sch.update_from_pcb", json!({})).unwrap()["changes"], json!([]));
    }

    fn crossed_session() -> Session {
        let mut s = crate::session_with(Project::new("t"));
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (d, x) in [("R1", 1000), ("R2", 2000)] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), "1000mil"], "designator": d})).unwrap();
        }
        for (t, x) in [("A", 800), ("B", 1200), ("B", 1800), ("A", 2200)] {
            s.run("sch.place.net_label", json!({"sheet": 0, "at": [format!("{x}mil"), "1000mil"], "text": t})).unwrap();
        }
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s
    }

    fn swap_board_names(s: &mut Session) {
        for c in &mut s.project.boards[0].components {
            c.designator = if c.designator == "R1" { "R2".into() } else { "R1".into() };
        }
    }

    #[test]
    fn a_pin_swap_on_the_second_unit_of_a_multi_unit_part_goes_back() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": ["2000mil", "4000mil"], "designator": "U1", "unit": 1})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": ["2000mil", "2000mil"], "designator": "U1", "unit": 2})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1500mil", "2100mil"], "text": "A"})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1500mil", "1900mil"], "text": "B"})).unwrap();
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("pcb.swap_pins", json!({"pins": ["U1.5", "U1.6"]})).unwrap();
        let r = s.run("sch.update_from_pcb", json!({})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        assert!(r["changes"].as_array().unwrap().iter().any(|c| c["action"] == "Swap Pins"), "{r}");
        let unit2 = s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            sch::Kind::Component(c) if c.designator == "U1" && c.part == 2 => Some(c.clone()),
            _ => None,
        }).unwrap();
        let pin = |n: &str| unit2.symbol.pins.iter().find(|p| p.number == n).unwrap();
        assert!(pin("6").at.y > 0 && pin("6").name == "IN-", "pin 6 moved to the IN+ spot: {:?}", unit2.symbol.pins);
        assert!(pin("5").at.y < 0 && pin("5").name == "IN+", "pin 5 moved to the IN- spot: {:?}", unit2.symbol.pins);
    }

    #[test]
    fn another_part_sharing_a_designator_does_not_give_its_pin_names_to_the_linked_part() {
        let mut s = session();
        s.run("sch.place.part", json!({"sheet": 0, "part": "LED-0603", "at": ["4000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.swap_pins", json!({"pins": ["R1.1", "R1.2"]})).unwrap();
        let r = s.run("sch.update_from_pcb", json!({})).unwrap();
        assert!(r["changes"].as_array().unwrap().iter().any(|c| c["action"] == "Swap Pins"), "{r}");
        let resistor = s.project.sch_components().find(|(_, c)| c.designator == "R1" && c.lib_ref == "RES-0603").unwrap().1;
        assert!(resistor.symbol.pins.iter().all(|p| p.name == p.number), "the resistor keeps its own pin names: {:?}", resistor.symbol.pins);
    }

    #[test]
    fn a_linked_designator_swap_goes_back_and_is_not_read_as_a_pin_swap() {
        let mut s = session();
        let r1 = sch_part(&s, "R1").unwrap().unique_id;
        let r2 = sch_part(&s, "R2").unwrap().unique_id;
        swap_board_names(&mut s);
        let r = s.run("sch.update_from_pcb", json!({})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        let changes = r["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 2, "{r}");
        assert!(changes.iter().all(|c| c["action"] == "Change Designator"), "{r}");
        let details: Vec<&str> = changes.iter().map(|c| c["detail"].as_str().unwrap()).collect();
        assert!(details.contains(&"R1 to R2") && details.contains(&"R2 to R1"), "{r}");
        assert_eq!((sch_part(&s, "R2").unwrap().unique_id, sch_part(&s, "R1").unwrap().unique_id), (r1, r2));
        let n = coppercraft_connect::netlist(&s.project);
        assert_eq!((n.net_of("R2", "1"), n.net_of("R1", "2")), (Some("A"), Some("B")));
        assert_eq!(s.run("sch.update_from_pcb", json!({})).unwrap()["changes"], json!([]));
        // Pads whose nets read as the other part's pins on the swapped designators are still no pin swap.
        let mut c = crossed_session();
        let symbols = ["R1", "R2"].map(|d| sch_part(&c, d).unwrap().symbol);
        swap_board_names(&mut c);
        let r = c.run("sch.update_from_pcb", json!({})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        assert!(r["changes"].as_array().unwrap().iter().all(|c| c["action"] == "Change Designator"), "{r}");
        assert_eq!(["R1", "R2"].map(|d| sch_part(&c, d).unwrap().symbol), symbols);
        let n = coppercraft_connect::netlist(&c.project);
        assert_eq!((n.net_of("R2", "1"), n.net_of("R2", "2"), n.net_of("R1", "1"), n.net_of("R1", "2")), (Some("A"), Some("B"), Some("B"), Some("A")));
    }
}
