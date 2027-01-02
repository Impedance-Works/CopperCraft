//! Checks: schematic ERC and the whole-design fab-readiness verdict.

use super::{P, push_sch};
use crate::{Command, Error, Session, params};
use coppercraft_connect::erc_options::{ErcOptions, Level, SLOT_NAMES, SLOTS, UNCONNECTED, slot};
use coppercraft_model::contact::{CONTACT_REACH, ROUNDING};
use coppercraft_model::geom::{Point, Rect, RectGrid, distance_to_segment, ring_contains, to_mm};
use coppercraft_model::sch::PinType;
use coppercraft_model::{Project, param, pcb, sch};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

mod board_match;
mod markers;
pub(super) use markers::rules as marker_rules;
mod more;
mod options;
mod words;
pub(super) use more::loc;
pub use more::{NO_ERC_RULES, erc_with_suppressed, title};

pub fn all() -> Vec<&'static Command> {
    let mut v: Vec<&'static Command> = vec![&SCH_ERC, &SCH_NO_ERC, &DESIGN_CHECK];
    v.extend(options::all());
    v
}

/// A schematic item a violation points at.
#[derive(Debug, Clone, Serialize)]
pub struct SchRef {
    pub sheet: usize,
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ErcViolation {
    pub kind: &'static str,
    /// `error` and `fatal` block fabrication readiness; `warning` is advisory. Filled in at the end
    /// from the level of the kind, except where the connection matrix gives it.
    pub severity: &'static str,
    pub message: String,
    pub fix: String,
    pub at: Option<Point>,
    /// The net it is about, when it is about a whole net: a No ERC marker on a wire of it waives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// The two types that met, when the connection matrix gives the level: its row and column.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub types: Option<[&'static str; 2]>,
    pub items: Vec<SchRef>,
}

impl ErcViolation {
    pub(super) fn blocking(&self) -> bool {
        matches!(self.severity, "error" | "fatal")
    }
}

struct PinInfo {
    sheet: usize,
    id: u64,
    at: Point,
    kind: PinType,
    name: String,
    no_connect: bool,
}

/// Every placed schematic pin by "designator.number".
fn pins(p: &Project) -> BTreeMap<(String, String), PinInfo> {
    let mut out = BTreeMap::new();
    for (si, sheet) in p.sheets.iter().enumerate() {
        for item in &sheet.items {
            let sch::Kind::Component(c) = &item.kind else { continue };
            for pin in c.symbol.pins.iter().filter(|pin| pin.part == 0 || pin.part == c.part) {
                out.insert((c.designator.clone(), pin.number.clone()), PinInfo { sheet: si, id: item.id.0, at: c.placement.apply(pin.hot()), kind: pin.electrical, name: pin.name.clone(), no_connect: pin.no_connect });
            }
        }
    }
    out
}

/// Electrical rules check of the schematic.
pub fn erc(p: &Project) -> Vec<ErcViolation> {
    erc_marked(p, &ErcOptions::from_params(&p.params), true)
}

/// The check at the levels of `opts`; without `honour_markers`, what No ERC markers waive is
/// reported too.
fn erc_marked(p: &Project, opts: &ErcOptions, honour_markers: bool) -> Vec<ErcViolation> {
    // Objects inside a compile mask are not checked.
    let (whole, masked) = (p, coppercraft_connect::compiled(p));
    // A sheet used several times is checked once for each use, but its drawing only once.
    let design = coppercraft_connect::channels::expand(p);
    let (drawing, p) = (&*masked, &*design.project);
    let drawn_names = design.drawn_names();
    let drawn = |d: &str| drawn_names.get(d).cloned().unwrap_or_else(|| d.to_string());
    let mut out: Vec<ErcViolation> = design.issues.iter().map(|i| ErcViolation { kind: if i.clash { "duplicate_sheet_index" } else { "repeated_sheet" }, message: i.message.clone(), fix: i.fix.clone(), at: drawing.sheets[i.sheet].items.iter().find(|x| x.id == i.id).and_then(|x| if let sch::Kind::SheetSymbol(ss) = &x.kind { Some(ss.at) } else { None }), items: vec![SchRef { sheet: i.sheet, id: i.id.0, pin: None }], ..Default::default() }).collect();
    let netlist = coppercraft_connect::netlist_of(&design);
    let pins = pins(p);
    let pins = &pins;
    let markers = if honour_markers { markers::Markers::new(p, &netlist, pins) } else { markers::Markers::default() };
    let waived_pin = |pi: &PinInfo, kind| markers.waives(pi.sheet, pi.at, kind);
    let wanted = |kind| opts.level_of(kind) != Some(Level::NoReport);
    let pref = |d: &str, n: &str, pi: &PinInfo| SchRef { sheet: pi.sheet, id: pi.id, pin: Some(format!("{d}.{n}")) };

    // Designators: unannotated and duplicated.
    let mut seen: HashMap<(String, u32), Vec<SchRef>> = HashMap::new();
    let mut units: BTreeMap<String, (u32, Vec<u32>, Point, SchRef)> = BTreeMap::new();
    for (si, sheet) in p.sheets.iter().enumerate() {
        for item in &sheet.items {
            let sch::Kind::Component(c) = &item.kind else { continue };
            let r = SchRef { sheet: si, id: item.id.0, pin: None };
            if c.part_count > 1 && !c.designator.ends_with('?') {
                let e = units.entry(c.designator.clone()).or_insert_with(|| (c.part_count, vec![], c.placement.at, r.clone()));
                e.1.push(c.part);
            }
            if c.designator.ends_with('?') || c.designator.is_empty() {
                out.push(ErcViolation { kind: "unannotated", message: format!("{} is not numbered", if c.designator.is_empty() { "a component" } else { &c.designator }), fix: "run sch.tools.annotate {}".into(), at: Some(c.placement.at), items: vec![r], ..Default::default() });
                continue;
            }
            seen.entry((c.designator.clone(), c.part)).or_default().push(r);
        }
    }
    let mut dups: Vec<_> = seen.into_iter().filter(|(_, v)| v.len() > 1).collect();
    dups.sort_by(|a, b| a.0.cmp(&b.0));
    for ((d, _), items) in dups {
        out.push(ErcViolation { kind: if units.contains_key(&d) { "duplicate_sub_parts" } else { "duplicate_designator" }, message: format!("{} components are all called {d}", items.len()), fix: { let d = drawn(&d); format!("rename all but one with sch.set_param {{\"name\": \"Designator\"}}, or set them to {}? and run sch.tools.annotate", d.trim_end_matches(|c: char| c.is_ascii_digit())) }, at: None, items, ..Default::default() });
    }

    // Units of a multi-unit part that are not on any sheet: their pins float.
    for (d, (count, placed, at, representative)) in units {
        let missing: Vec<String> = (1..=count).filter(|u| !placed.contains(u)).map(|u| format!("{d}{}", (b'A' + (u - 1) as u8) as char)).collect();
        if !missing.is_empty() {
            out.push(ErcViolation { kind: "missing_unit", message: format!("{} not placed (the other units of {d} are)", missing.join(", ")), fix: format!("place the unit with sch.place.part {{\"part\": ..., \"designator\": \"{}\"}}, or ignore it if the unit is deliberately unused", drawn(&d)), at: Some(at), items: vec![representative], ..Default::default() });
        }
    }

    // Text on top of other text, a part body, a wire or a port symbol; then symbols and wires
    // on top of each other.
    let (texts, objects) = (wanted("overlapping_text"), wanted("overlapping_objects"));
    for (si, sheet) in drawing.sheets.iter().enumerate() {
        let r = |id: coppercraft_model::Id| SchRef { sheet: si, id: id.0, pin: None };
        for (t, hit, other) in if texts { sch::text_overlaps(sheet) } else { vec![] } {
            let fix = if t.label != 0 { "sch.labels.tidy {} moves part text to a clear spot (text placed by hand only when `designators` names its part), or sch.label.move one by hand; if neither finds room, move the part, port or wire (edit.move)" } else { "move the text, port or wire so they no longer cross (edit.move), or shorten the text" };
            out.push(ErcViolation { kind: "overlapping_text", message: format!("{} overlaps {hit} on sheet {}", t.what, sheet.name), fix: fix.into(), at: Some(t.rect.centre()), items: vec![r(t.item), r(other)], ..Default::default() });
        }
        for c in if objects { sch::symbol_overlaps(sheet) } else { vec![] } {
            let [a, b] = &c.what;
            out.push(ErcViolation { kind: "overlapping_objects", message: format!("{a} overlaps {b} on sheet {}", sheet.name), fix: "move one of them apart (edit.move) or redraw the wire around it; for pin names, shorten or hide them in the symbol".into(), at: Some(c.at), items: vec![r(c.items[0]), r(c.items[1])], ..Default::default() });
        }
    }

    // Objects past the sheet border or under the title block: they print off the page or hide it.
    for (si, sheet) in drawing.sheets.iter().enumerate() {
        let Some((area, block)) = coppercraft_model::frame::drawing_area(drawing, sheet) else { continue };
        for item in &sheet.items {
            let b = coppercraft_model::frame::item_box(item);
            if b.is_empty() {
                continue;
            }
            let r = SchRef { sheet: si, id: item.id.0, pin: None };
            let what = coppercraft_model::frame::item_name(item);
            // A title column is outside the drawing area, so ask about the title block first there.
            let column = block.min.x >= area.max.x && !block.is_empty() && block.contains(b.centre());
            let inside = area.contains(b.min) && area.contains(b.max);
            if !inside && !column {
                out.push(ErcViolation { kind: "outside_sheet", message: format!("{what} on {} is outside the sheet border", sheet.name), fix: "move it inside the border (edit.move), or give the sheet a bigger paper with sch.sheet.set {\"size\": \"A3\"}".into(), at: Some(b.centre()), items: vec![r], ..Default::default() });
            } else if column || (!block.is_empty() && b.intersects(&block)) {
                out.push(ErcViolation { kind: "under_title_block", message: format!("{what} on {} is under the title block", sheet.name), fix: "move it clear of the sheet title block (edit.move), or give the sheet a bigger paper or a smaller title block with sch.sheet.set {\"template\": \"Compact\"}".into(), at: Some(b.centre()), items: vec![r], ..Default::default() });
            }
        }
    }

    // Pins on no net, and nets with one pin.
    let on_net: HashSet<(&str, &str)> = netlist.nets.iter().flat_map(|net| net.pins.iter().map(|r| (r.designator.as_str(), r.pin.as_str()))).collect();
    for ((d, n), pi) in pins {
        // The matrix says by type which pins may be left open; a level set for the kind covers them all.
        let level = opts.levels.get("unconnected_pin").copied().unwrap_or(opts.matrix[slot(pi.kind)][UNCONNECTED]);
        let Some(severity) = level.report_code() else { continue };
        if d.ends_with('?') || pi.no_connect || on_net.contains(&(d.as_str(), n.as_str())) {
            continue;
        }
        out.push(ErcViolation { kind: "unconnected_pin", severity, message: format!("{d}.{n} ({}) is not connected to anything", pi.name), fix: format!("wire it with sch.connect {{\"from\": \"{d}.{n}\", ...}}, or mark it unused with sch.place.no_erc {{\"pin\": \"{d}.{n}\"}}"), at: Some(pi.at), types: Some([SLOT_NAMES[slot(pi.kind)], SLOT_NAMES[UNCONNECTED]]), items: vec![pref(d, n, pi)], ..Default::default() });
    }
    for net in &netlist.nets {
        let [only] = net.pins.as_slice() else { continue };
        let Some(pi) = pins.get(&(only.designator.clone(), only.pin.clone())) else { continue };
        out.push(ErcViolation { kind: "single_pin_net", message: format!("net {} has only one pin, {}.{}", net.name, only.designator, only.pin), fix: format!("connect another pin to {} (a power port or net label of the same name joins it), or mark {}.{} with sch.place.no_erc", net.name, only.designator, only.pin), at: Some(pi.at), net: Some(net.name.clone()), items: vec![pref(&only.designator, &only.pin, pi)], ..Default::default() });
    }

    // Driving: inputs need a driver, power-input nets need a source, two outputs fight.
    let mut powered_nets = HashSet::new();
    for (sheet, data) in p.sheets.iter().enumerate() {
        for item in &data.items {
            if matches!(item.kind, sch::Kind::PowerPort(_))
                && let Some(net) = netlist.items.get(&(sheet, item.id))
            {
                powered_nets.insert(net.as_str());
            }
        }
    }
    for net in &netlist.nets {
        let kinds: Vec<(&coppercraft_connect::PinRef, &PinInfo)> = net.pins.iter().filter_map(|r| pins.get(&(r.designator.clone(), r.pin.clone())).map(|pi| (r, pi))).collect();
        let has = |f: &dyn Fn(PinType) -> bool| kinds.iter().any(|(_, pi)| f(pi.kind));
        let refs = |rule, kind| kinds.iter()
            .filter(|(_, pi)| pi.kind == kind && !waived_pin(pi, rule))
            .map(|(r, pi)| pref(&r.designator, &r.pin, pi))
            .collect::<Vec<_>>();
        let first_at = |items: &[SchRef]| kinds.iter().find(|(_, pi)| items.first().is_some_and(|i| (i.sheet, i.id) == (pi.sheet, pi.id))).map(|(_, pi)| pi.at);
        let drives = |k: PinType| !matches!(k, PinType::Input | PinType::Power);
        if !has(&drives) && !has(&|k| k == PinType::Power) {
            let items = refs("undriven_input", PinType::Input);
            if !items.is_empty() {
                out.push(ErcViolation { kind: "undriven_input", message: format!("net {}: inputs with nothing driving them", net.name), fix: "connect an output, a pull resistor or a connector pin to the net".into(), at: first_at(&items), net: Some(net.name.clone()), items, ..Default::default() });
            }
        }
        if !has(&drives) && !powered_nets.contains(net.name.as_str()) {
            let items = refs("power_without_source", PinType::Power);
            if !items.is_empty() {
                out.push(ErcViolation { kind: "power_without_source", message: format!("power net {}: power pins with no source", net.name), fix: "connect a regulator output, a connector or another supply to the net".into(), at: first_at(&items), net: Some(net.name.clone()), items, ..Default::default() });
            }
        }
        // Waiving one pin does not change what drives its net or waive other pins.
        let outputs = refs("output_conflict", PinType::Output);
        if outputs.len() > 1 && let Some(severity) = opts.pins(PinType::Output, PinType::Output).report_code() {
            out.push(ErcViolation { kind: "output_conflict", severity, message: format!("net {}: {} outputs drive each other", net.name, outputs.len()), fix: "only one output per net: split the net or use open-collector pins".into(), at: first_at(&outputs), net: Some(net.name.clone()), types: Some([SLOT_NAMES[slot(PinType::Output)]; 2]), items: outputs });
        }
        // The first pin of each type covers unlike pairs. Same-type pairs need one more pin, which
        // for a supply output must be on another symbol.
        let mut representatives = [[None; 2]; SLOTS];
        for (i, (_, pin)) in kinds.iter().enumerate() {
            if waived_pin(pin, "pin_conflict") {
                continue;
            }
            let [first, second] = &mut representatives[slot(pin.kind)];
            match *first {
                None => *first = Some(i),
                Some(f) if second.is_none() && (pin.kind != PinType::PowerOutput || (kinds[f].1.sheet, kinds[f].1.id) != (pin.sheet, pin.id)) => *second = Some(i),
                _ => {}
            }
        }
        let mut pairs = Vec::new();
        for (i, [first, second]) in representatives.iter().copied().enumerate() {
            let Some(first) = first else { continue };
            for other in second.into_iter().chain(representatives[i + 1..].iter().filter_map(|r| r[0])) {
                pairs.push((first.min(other), first.max(other)));
            }
        }
        pairs.sort_unstable();
        for (i, j) in pairs {
            let ((ra, a), (rb, b)) = (kinds[i], kinds[j]);
            let (x, y) = if slot(a.kind) <= slot(b.kind) { (a.kind, b.kind) } else { (b.kind, a.kind) };
            if (x, y) == (PinType::Output, PinType::Output) {
                continue;
            }
            let Some(severity) = opts.pins(x, y).report_code() else { continue };
            out.push(ErcViolation { kind: "pin_conflict", severity, message: format!("net {}: {:?} pin {}.{} and {:?} pin {}.{} should not share a net", net.name, a.kind, ra.designator, ra.pin, b.kind, rb.designator, rb.pin), fix: "change a pin's electrical type in the symbol if it is wrong, split the net, or set this pair to No Report with sch.erc.set_matrix".into(), at: Some(a.at), net: Some(net.name.clone()), types: Some([a.kind, b.kind].map(|k| SLOT_NAMES[slot(k)])), items: vec![pref(&ra.designator, &ra.pin, a), pref(&rb.designator, &rb.pin, b)] });
        }
    }
    // A wire joins every pin end it crosses, so one drawn straight over a two-pin part shorts it.
    let mut pin_counts: HashMap<&str, usize> = HashMap::new();
    pins.keys().for_each(|(d, _)| *pin_counts.entry(d.as_str()).or_default() += 1);
    for (si, sheet) in p.sheets.iter().enumerate() {
        // The sheet's pin ends in a grid: each wire tests only the pins near it, in pin order.
        let here: Vec<(&(String, String), &PinInfo)> = pins.iter().filter(|(_, pi)| pi.sheet == si).collect();
        // A junction or power port on a pin says the wire over it is meant to join it.
        let marks: Vec<Point> = sheet.items.iter().filter_map(|i| match &i.kind {
            sch::Kind::Junction { at } => Some(*at),
            sch::Kind::PowerPort(x) => Some(x.at),
            _ => None,
        }).collect();
        let grid = RectGrid::from_entries(10_160_000, here.iter().enumerate().map(|(i, (_, pi))| (i, Rect::new(pi.at, pi.at))).collect());
        for item in &sheet.items {
            let sch::Kind::Wire { points, .. } = &item.kind else { continue };
            let mut near = vec![];
            for w in points.windows(2) {
                grid.any_candidate(Rect::new(w[0], w[1]).inflate(CONTACT_REACH as i64), |i, _| {
                    near.push(i);
                    false
                });
            }
            near.sort_unstable();
            near.dedup();
            // A pin a little off this wire may be on another one instead; then it has that one's net.
            let net = netlist.items.get(&(si, item.id)).map(String::as_str);
            near.retain(|&i| {
                let ((d, n), pin) = here[i];
                let off = points.windows(2).map(|w| distance_to_segment(pin.at, w[0], w[1])).fold(f64::INFINITY, f64::min);
                off <= ROUNDING || off <= CONTACT_REACH && netlist.net_of(d, n) == net
            });
            let ends = |i: usize| points.iter().any(|v| v.distance(here[i].1.at) <= CONTACT_REACH);
            // A bigger part's pins the wire runs past join its net too. Pins it ends on, pins a marker
            // waives, pins with a junction or power port on them, and pins that share a name (a row
            // of GND), are meant.
            let settled = |i: usize| {
                let ((d, n), pi) = here[i];
                marks.iter().any(|m| m.distance(pi.at) <= ROUNDING) && net.is_some_and(|w| netlist.net_of(d, n) == Some(w))
            };
            for part in near.chunk_by(|&x, &y| here[x].0.0 == here[y].0.0) {
                let d = &here[part[0]].0.0;
                let over: Vec<_> = part.iter().filter(|&&i| !ends(i) && !waived_pin(here[i].1, "wire_over_pin") && !settled(i)).map(|&i| here[i]).collect();
                let one_name = part.len() > 1 && !here[part[0]].1.name.is_empty() && part.iter().all(|&i| here[i].1.name == here[part[0]].1.name);
                if over.is_empty() || one_name || pin_counts[d.as_str()] < 3 {
                    continue;
                }
                let names: Vec<String> = over.iter().map(|((_, n), _)| format!("{d}.{n}")).collect();
                let (names, first) = (names.join(", "), over[0]);
                let net = netlist.net_of(d, &first.0.1).unwrap_or("its net");
                let items = std::iter::once(SchRef { sheet: si, id: item.id.0, pin: None }).chain(over.iter().map(|((_, n), pi)| pref(d, n, pi))).collect();
                out.push(ErcViolation { kind: "wire_over_pin", message: format!("a wire runs over {names} without ending there, which joins {} to net {net}", if over.len() == 1 { "it" } else { "them" }), fix: format!("move the wire clear of {names} (sch.connect detours on its own), put a junction or power port on each pin that belongs on {net}, or give it a corner on each pin that belongs on {net} (sch.wire.vertex with split: true, `index` the segment that crosses the pin, counted from 0, and `to` the pin's end)"), at: Some(first.1.at), items, ..Default::default() });
            }
            for (i, &x) in near.iter().enumerate() {
                let ((d, a), pa) = here[x];
                let Some(&y) = near[i + 1..].iter().find(|&&y| here[y].0.0 == *d) else { continue };
                let ((_, b), pb) = here[y];
                if (ends(x) && ends(y)) || pin_counts[d.as_str()] != 2 || waived_pin(pa, "wire_through_pin") || waived_pin(pb, "wire_through_pin") {
                    continue;
                }
                out.push(ErcViolation { kind: "wire_through_pin", message: format!("a wire runs across both ends of {d}, so {d}.{a} and {d}.{b} are joined and the part does nothing"), fix: format!("split the wire at {d}: end one piece on {d}.{a} and start the other on {d}.{b}, or move the wire clear of the part (sch.connect detours on its own)"), at: Some(pa.at), items: vec![SchRef { sheet: si, id: item.id.0, pin: None }, pref(d, a, pa), pref(d, b, pb)], ..Default::default() });
            }
        }
    }
    out.extend(more::run(&more::Ctx { p, drawing, whole, design: &design, netlist: &netlist, pins, opts, powered: &powered_nets }));
    out.retain(|v| !markers.waive(v));
    set_levels(opts, &mut out);
    // Point at the drawn sheets, and say once what is the same in every channel.
    if design.repeated() {
        let mut said = HashSet::new();
        out.retain_mut(|v| {
            v.items.iter_mut().for_each(|r| r.sheet = design.instances[r.sheet].sheet);
            said.insert((v.kind, v.message.clone(), v.at, v.items.iter().map(|r| (r.sheet, r.id, r.pin.clone())).collect::<Vec<_>>()))
        });
    }
    out
}

/// Give each violation the level of its kind, and drop the ones at No Report. The connection matrix
/// has already given a level to those it decides.
fn set_levels(opts: &ErcOptions, out: &mut Vec<ErcViolation>) {
    out.retain_mut(|v| {
        if let Some(level) = opts.level_of(v.kind) {
            v.severity = level.report_code().unwrap_or("");
        }
        !v.severity.is_empty()
    });
}

/// A schematic object in words: "Pin R1.2", "Component R1 on Sheet1", "a wire on Sheet1".
pub fn describe(p: &Project, r: &SchRef) -> String {
    if let Some(pin) = &r.pin {
        return format!("Pin {pin}");
    }
    let Some(sheet) = p.sheets.get(r.sheet) else { return format!("item {}", r.id) };
    match sheet.items.iter().find(|i| i.id.0 == r.id) {
        Some(i) if matches!(i.kind, sch::Kind::Component(_)) => format!("Component {} on {}", coppercraft_model::frame::item_name(i), sheet.name),
        Some(i) => format!("{} on {}", coppercraft_model::frame::item_name(i), sheet.name),
        None => format!("item {}", r.id),
    }
}

/// Placed components with nothing to put on a board, each said once. An imported drawing with no pins is not a part.
fn no_footprints(s: &Session) -> Vec<ErcViolation> {
    const KIND: &str = "no_footprint";
    let mut said = HashSet::new();
    let sheets = coppercraft_connect::compiled(&s.project);
    sheets.sheets.iter().enumerate().flat_map(|(si, sheet)| sheet.items.iter().map(move |i| (si, i))).filter_map(|(si, item)| {
        let sch::Kind::Component(c) = &item.kind else { return None };
        let imported_drawing = c.symbol.pins.is_empty() && item.origin.is_some();
        if imported_drawing || !c.attrs.kind.on_board() || !super::choosefp::no_footprint(s, c) {
            return None;
        }
        // The units of one part share a footprint; unnumbered parts cannot be told apart by name.
        if !c.designator.ends_with('?') && !said.insert(c.designator.clone()) {
            return None;
        }
        Some(ErcViolation { kind: KIND, message: format!("{}, so Update PCB leaves it off the board", super::choosefp::lacking(c, &c.designator)), fix: format!("{}; or, if it does not belong on the board, {}", super::choosefp::choose_footprint(s, c), super::needs::mark(&super::channels::drawn(&s.project, &c.designator))), at: Some(c.placement.at), items: vec![SchRef { sheet: si, id: item.id.0, pin: None }], ..Default::default() })
    }).collect()
}

/// What the library is needed for: parts with no footprint, and pins with no pad on theirs. With
/// `true` for the ones a No ERC marker on the part waives.
fn library_checks(s: &Session, opts: &ErcOptions) -> Vec<(ErcViolation, bool)> {
    let wanted = |kind| opts.level_of(kind) != Some(Level::NoReport);
    let mut v = if wanted("no_footprint") { no_footprints(s) } else { vec![] };
    if wanted(more::library::KIND) {
        v.extend(more::library::pin_mappings(s));
    }
    set_levels(opts, &mut v);
    v.into_iter().map(|v| {
        let marked = v.at.zip(v.items.first()).is_some_and(|(at, r)| markers::marked(&s.project.sheets[r.sheet], at, v.kind));
        (v, marked)
    }).collect()
}

/// The electrical rules, and what they need the library for: what `sch.erc` reports.
pub(super) fn erc_with_library(s: &Session) -> Vec<ErcViolation> {
    erc_at(s, &ErcOptions::from_params(&s.project.params))
}

fn erc_at(s: &Session, opts: &ErcOptions) -> Vec<ErcViolation> {
    let mut v = erc_marked(&s.project, opts, true);
    v.extend(library_checks(s, opts).into_iter().filter(|(_, marked)| !marked).map(|(v, _)| v));
    v
}

/// One violation as JSON: its fields, its kind in words (`title`) and its objects in words.
fn violation_json(p: &Project, x: &ErcViolation) -> Value {
    let mut j = json!(x);
    j["title"] = json!(title(x.kind));
    j["objects"] = json!(x.items.iter().map(|r| describe(p, r)).collect::<Vec<_>>());
    j
}

pub(super) fn erc_json(p: &Project, v: &[ErcViolation]) -> Value {
    let errors = v.iter().filter(|x| x.blocking()).count();
    let list: Vec<Value> = v.iter().map(|x| violation_json(p, x)).collect();
    json!({"count": v.len(), "errors": errors, "warnings": v.len() - errors, "violations": list})
}

cmd!(SCH_ERC, "sch.erc", "Electrical Rules Check", "Check the schematic: unnumbered or repeated designators, input pins connected to nothing, inputs and power pins nobody drives, outputs fighting, a net with two names or two nets with one, parts with no footprint; net labels, power ports, wire ends and directives on nothing; bus names, sheet symbols, ports and harnesses that do not add up; differential pairs with a side missing. The levels are the project's (sch.erc.options), based on Altium's (an unwired supply pin warns, an IO pin tied to a supply does not, while an output on a supply or two outputs still clash; an imported Altium project keeps its own matrix), so some checks are off: to hear of every open pin give `unconnected_pin` a level with sch.erc.set_level, and `overlapping_text` and `overlapping_objects` to find things drawn on top of each other. Each violation has its `kind`, that kind in words (`title`), the items, where it is (`at`) and how to fix it. `show_suppressed: true` adds `suppressed`: what No ERC markers waive, so a waiver that hides a real mistake can be found. `show_not_reported: true` adds `not_reported`: what the checks and the pairs of types at No Report would say, so you can see what turning one on would bring. `types` on a violation names the row and column of the connection matrix that gave its level. `missing_sheets` names any sheet the project was opened without because its file was missing, whose parts and connections are not in this check.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(rename = "show_not_reported")] _quiet: Option<Value>, #[serde(rename = "show_suppressed")] _suppressed: Option<Value> }
        if !v.is_null() {
            params::<A>("sch.erc", v.clone())?;
        }
        let opts = ErcOptions::from_params(&s.project.params);
        let quiet = v["show_not_reported"].as_bool().unwrap_or(false);
        let mut found = erc_at(s, &if quiet { opts.all_reported() } else { opts.clone() });
        let silent = if quiet { options::take_not_reported(&opts, &mut found) } else { vec![] };
        let mut j = erc_json(&s.project, &found);
        if let Some(m) = super::eco::missing_sheets(s) {
            j["missing_sheets"] = json!(m);
        }
        if quiet {
            j["not_reported"] = json!(silent.iter().map(|x| violation_json(&s.project, x)).collect::<Vec<_>>());
        }
        if v["show_suppressed"].as_bool().unwrap_or(false) {
            let waived: Vec<Value> = erc_with_suppressed(&s.project).iter().chain(&library_checks(s, &opts)).filter(|(_, suppressed)| *suppressed).map(|(x, _)| violation_json(&s.project, x)).collect();
            j["suppressed"] = json!(waived);
        }
        Ok(j)
    });

cmd!(SCH_NO_ERC, "sch.place.no_erc", "Generic No ERC", "Mark a pin as deliberately unconnected (`pin`: \"J1.A8\"), or place the marker at `at` on `sheet`, so ERC does not report what is there. On its own it suppresses every violation at that spot. Set `violation` to an ERC kind such as `pin_conflict`, or to a list of them, to suppress only those; `connections` stands for every pin and wiring check at once. On a wire, away from a pin end, the marker covers that whole wire and what is reported about its net (two names, nothing driving it); on a bus it covers that bus; on a blanket edge it covers everything inside that blanket. sch.erc {\"show_suppressed\": true} lists what markers hide.", edits: true,
    example: json!({"pin": "J1.A8"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { pin: Option<String>, sheet: Option<usize>, at: Option<P>, #[serde(default)] violation: Value }
        let a: A = params("sch.place.no_erc", v)?;
        let violation = markers::rules(&a.violation)?;
        let (sheet, at) = match (a.pin, a.at) {
            (Some(r), _) => {
                let (d, n) = r.rsplit_once('.').ok_or_else(|| Error::Refused(format!("`{r}` is not a pin (write it as J1.SBU1)")))?;
                let all = pins(&s.project);
                let pi = all.get(&(super::channels::drawn(&s.project, d), n.to_string())).ok_or_else(|| Error::Refused(format!("no schematic pin {r}{} (inspect.pins lists a part's pins)", super::design::name_hint(&s.project, &super::channels::drawn(&s.project, d), n))))?;
                (pi.sheet, pi.at)
            }
            (None, Some(p)) => (a.sheet.unwrap_or(0), p.pt()),
            (None, None) => return Err(Error::Refused("give the `pin` to mark, or `sheet` and `at`".into())),
        };
        push_sch(s, sheet, sch::Kind::NoErc { at, violation })
    });

// ---- design.check

/// The board outline as one closed ring of points.
pub(super) fn outline_ring(b: &pcb::Board) -> Vec<Point> {
    edge_ring(&b.outline)
}

/// A closed run of edges as points, its arcs flattened.
pub(super) fn edge_ring(edges: &[pcb::Edge]) -> Vec<Point> {
    let mut ring = vec![];
    for e in edges {
        match e {
            pcb::Edge::Line { a, .. } => ring.push(*a),
            pcb::Edge::Arc { arc } => {
                let pts = arc.flatten(10_000);
                ring.extend(pts[..pts.len().saturating_sub(1)].iter().copied());
            }
        }
    }
    ring
}

/// How far a connector may sit inside the outline before a cable cannot reach it.
const EDGE_SLACK: i64 = 1_000_000;

/// Connectors a cable plugs into (USB, barrel jacks, RJ45, card edges) whose courtyard is more
/// than 1 mm inside the board outline.
fn edge_connectors(b: &pcb::Board) -> Vec<Value> {
    let ring = outline_ring(b);
    if ring.len() < 3 {
        return vec![];
    }
    let mut out = vec![];
    for c in &b.components {
        let text = format!("{} {}", c.footprint.name, c.footprint.description).to_ascii_lowercase();
        if !["usb", "barrel", "jack", "rj45", "edge"].iter().any(|w| text.contains(w)) {
            continue;
        }
        let mut pts: Vec<Point> = c.footprint.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Track { layer, a, b, .. } if layer.is_courtyard() => Some([*a, *b]),
            _ => None,
        }).flatten().collect();
        if pts.is_empty() {
            pts = c.footprint.items.iter().filter_map(|i| match &i.kind { pcb::Kind::Pad(p) => Some(p.at), _ => None }).collect();
        }
        let pts: Vec<Point> = pts.into_iter().map(|p| c.placement.apply(p)).collect();
        if pts.is_empty() || pts.iter().any(|p| !ring_contains(&ring, *p)) {
            continue; // overhangs the edge, or touches it
        }
        let n = ring.len();
        let gap = pts.iter().flat_map(|p| (0..n).map(move |k| (p, k))).map(|(p, k)| distance_to_segment(*p, ring[k], ring[(k + 1) % n])).fold(f64::MAX, f64::min);
        if gap > EDGE_SLACK as f64 {
            out.push(json!(format!("{} ({}) is {:.2} mm in from the board edge: a plug cannot reach it", c.designator, c.footprint.name, to_mm(gap.round() as i64))));
        }
    }
    out
}

/// Pads that sit outside the board outline.
fn off_board(b: &pcb::Board) -> Vec<String> {
    let ring = outline_ring(b);
    if ring.len() < 3 {
        return vec![];
    }
    b.components.iter().filter(|c| c.footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Pad(p) if !ring_contains(&ring, c.placement.apply(p.at))))).map(|c| c.designator.clone()).collect()
}

#[derive(Serialize)]
pub(super) struct Check {
    pub name: &'static str,
    pub ok: bool,
    /// Blocking checks decide `ready`; the others are advice.
    pub blocking: bool,
    pub count: usize,
    pub details: Vec<Value>,
    /// How many of `count` are not in `details`, and how to see them.
    #[serde(skip_serializing_if = "Option::is_none")]
    more: Option<String>,
    pub fix: String,
    /// What is wrong, in one sentence for people.
    pub title: String,
    /// What to do about it, in plain words for people.
    pub advice: String,
}

/// What `design.check` says about a board.
#[derive(Serialize)]
pub(super) struct DesignCheck {
    /// Every blocking check passes.
    pub ready: bool,
    /// The blocking checks that do not.
    pub failing: Vec<&'static str>,
    board: Value,
    fab: Option<String>,
    panel: Value,
    diff_pairs: Vec<Value>,
    /// The parts that stand on the board with no 3D model, by designator.
    no_3d_model: Vec<String>,
    pub checks: Vec<Check>,
}

impl Check {
    /// Keep the first `limit` details and say how many that leaves out; 0 keeps them all.
    fn cut(&mut self, limit: usize) {
        if limit > 0 && self.count > limit {
            self.details.truncate(limit);
            self.more = Some(format!("{} more are not listed; add \"limit\": 0 to design.check to list all {}", self.count - limit, self.count));
        }
    }
}

fn check(name: &'static str, blocking: bool, details: Vec<Value>, fix: &str) -> Check {
    let (title, advice) = words::describe(name, &details, fix);
    Check { name, ok: details.is_empty(), blocking, count: details.len(), details, more: None, fix: if fix.is_empty() { String::new() } else { fix.into() }, title, advice }
}

cmd!(DESIGN_CHECK, "design.check", "Check Design for Fabrication", "One verdict on whether a board can be ordered: outline, ERC, DRC, unrouted connections, parts without an MPN (a warning, not blocking: the bare board can still be made), unnumbered designators, two parts sharing one designator, board out of step with the schematic (parts, pad nets, and a value, order number or DNP changed there since the last Update PCB), parts off the board, copper in keepouts, out-of-date polygon pours (which the fab exports refuse, on this board or one its panel embeds, whether or not DRC has the rule on), and net lengths against MatchedLengths rules, for net classes and differential pairs (`diff_pairs` lists each routed pair's lengths, and `no_3d_model` the parts with no 3D model, whose shape in the 3D view and in STEP files is made up from the footprint); it warns when an older CopperCraft imported the board, or one on the panel, from Altium and may have read it wrongly (`import_age`: import it again before making fab files, even when `ready` is true), a net has the same pins but another name on the board (`net_names`), a value is not its part number's, an alternate part has another footprint, the BOM uses a field only the board has, or a pair's width or gap differs from the DiffPairsRouting rule or it changes layer without a via pair; a MatchedLengths rule it could not check is named with its reason and fix (`unchecked_lengths`). `ready` is true when every blocking check passes; each failing check has `title` and `advice` in plain words for people, and `fix` for agents. The part number, value and datasheet checks cover the active variant's alternate parts in place of the parts they replace. As in its BOM, a part number or value the variant gives counts, a Comment stands in for a missing Value, and a part that is not fitted (by the variant or a `DNP` parameter) needs none. `variant` checks another variant than the active one, by name (\"\" is the base design). Each check lists its first `limit` problems (50 when left out, 0 for all): `count` is how many there are, and `more` says when some are not listed.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, variant: Option<String>, limit: Option<usize> }
        let a: A = params("design.check", v)?;
        Ok(json!(design_check(s, a.board, a.variant.as_deref(), a.limit.unwrap_or(50))?))
    });

/// The checks of `design.check`. `variant` as in the command; `limit` cuts each list, 0 keeps all.
pub(super) fn design_check(s: &Session, board: usize, variant: Option<&str>, limit: usize) -> Result<DesignCheck, Error> {
    let chosen = variant.map(|v| super::variants::with_active(&s.project, v)).transpose()?;
    let p = chosen.as_ref().unwrap_or(&s.project);
    p.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {} (pcb.board.add first)", board)))?;
    // A panel is checked with every copy of its embedded boards in place.
    let flat = super::pour::flat_for_checks(p, board).map_err(Error::Refused)?;
    let b = &flat;
    let (panel, panel_fails) = super::panelize::panel_checks(p, board, b);
    // Panel copies (`R1_3`) answer to the schematic part they came from.
    let sch_name = |d: &str| -> String { if panel.is_null() { d.to_string() } else { coppercraft_model::panel::base_designator(d).unwrap_or(d).to_string() } };
    let mut checks = vec![];
    let absent = s.sheets_not_opened();
    checks.push(check("sheets_opened", true, absent.iter().map(|n| json!(format!("{n} was missing when the project was opened, so its parts and connections are not in this check"))).collect(), super::eco::PUT_BACK));
    checks.push(check("outline", true, if b.outline.is_empty() { vec![json!("the board has no outline")] } else { vec![] }, "pcb.outline.rect or pcb.outline.polygon"));
    // Advice: there may be no way past it but a new import, which loses the edits made here.
    checks.push(check("import_age", false, coppercraft_gerber::import_warnings(b).into_iter().map(Value::from).collect(), "import the Altium project again (project.import_altium) and use the new project, making again any changes made here since: checks and fab files of this one can be wrong"));

    // The parts the board should have, one for each channel of a repeated sheet.
    let parts = coppercraft_connect::channels::expand(p).project;
    let e = erc_with_library(s);
    let (errs, warns): (Vec<_>, Vec<_>) = e.into_iter().partition(ErcViolation::blocking);
    checks.push(check("erc", true, errs.iter().map(|x| json!({"message": x.message, "fix": x.fix, "severity": x.severity})).collect(), "run sch.erc for item ids; fix each violation in the schematic"));

    let drc = super::design::drc(p, b).open;
    let unchecked_lengths = coppercraft_drc::unchecked_lengths(b);
    let length_labels: Vec<String> = unchecked_lengths.iter().map(coppercraft_drc::UncheckedRule::label).collect();
    let (unrouted, other): (Vec<_>, Vec<_>) = drc.into_iter().partition(|x| x.kind == coppercraft_drc::Kind::Unrouted);
    let (keepouts, other): (Vec<_>, Vec<_>) = other.into_iter().partition(|x| x.kind == coppercraft_drc::Kind::KeepOut);
    let (lengths, other): (Vec<_>, Vec<_>) = other.into_iter().partition(|x| x.kind == coppercraft_drc::Kind::MatchedLength);
    let (no_net, other): (Vec<_>, Vec<_>) = other.into_iter().partition(|x| x.kind == coppercraft_drc::Kind::NoNet);
    let is_unchecked_length = |x: &coppercraft_drc::Violation| x.kind == coppercraft_drc::Kind::UncheckedScope && length_labels.iter().any(|l| x.message.starts_with(l.as_str()));
    let (overhang, other): (Vec<_>, Vec<_>) = other.into_iter().filter(|x| !is_unchecked_length(x)).partition(|x| x.kind.severity() == "warning");
    checks.push(check("drc", true, other.iter().map(|x| json!({"message": x.message, "at": x.at})).collect(), "run pcb.drc for locations; move parts or tracks apart, widen or shorten as the message says"));
    checks.push(check("unrouted", true, unrouted.iter().map(|x| json!(x.message)).collect(), "route the listed connections with pcb.route (or pcb.place.line and vias), or cover them with a pour on that net"));
    // As the fab exports, which refuse these whatever the UnpouredPolygon rule says.
    checks.push(check("pours_current", true, coppercraft_pour::out_of_date(p, board).into_iter().map(Value::from).collect(), "pcb.pour.repour {\"board\": N} with the board the message names, then run design.check again"));

    let index = coppercraft_connect::variants::Index::new(&coppercraft_connect::channels::parts(p));
    let view = p.active_variant().map(|v| index.view(p, v, Some(b)));
    let active = view.as_ref();
    // Variant entries go by part: say which apply to nothing, and which parts they cannot find.
    let (mut broken, mut dormant) = (vec![], vec![]);
    if p.variants.iter().any(|v| !v.not_fitted.is_empty() || !v.overrides.is_empty()) {
        let unkeyed = coppercraft_connect::variants::unkeyed(&index, &p.variants, b);
        if !unkeyed.is_empty() {
            broken.push(json!(format!("no variant entry applies to {}: the board does not say which schematic part it is (pcb.update_from_schematic)", unkeyed.join(", "))));
        }
        for v in &p.variants {
            for r in index.dormant(p, v) {
                let key = serde_json::to_string(r).unwrap_or_default();
                let live = index.key(r.was()).is_some() || b.components.iter().any(|c| c.designator == r.was());
                let line = json!(format!("variant {}: the entry for {} applies to no part of the schematic{}; drop it with project.variant.exclude {{\"designators\": [{key}]}}{}", v.name, r.was(), if live { format!(", and the {} there is now is fitted", r.was()) } else { String::new() }, if live { format!(", then mark {} if the variant should leave it off (project.variant.fit)", r.was()) } else { String::new() }));
                if live || matches!(r, coppercraft_model::PartRef::Name { .. }) { broken.push(line) } else { dormant.push(line) }
            }
        }
    }
    checks.push(check("variants", true, broken, "fix each listed entry; project.variant.list shows every variant's entries"));
    checks.push(check("dormant_variant_entries", false, dormant, "drop entries for parts that are gone with project.variant.exclude"));
    // The parameters its BOM line is made from. The BOM drops a part with a DNP parameter.
    let bill = super::bom_checks::rows(s, p, Some(b), active.map(|v| v.name.as_str()))?;
    let mut lines: Vec<&coppercraft_outjob::Line> = bill.lines.iter().collect();
    lines.sort_by_key(|l| l.index.unwrap_or(usize::MAX));
    let design = coppercraft_connect::channels::parts(p);
    let sch_parts = coppercraft_outjob::Parts::new(&design, &index, Some(b));
    let filled = |params: &[coppercraft_model::Param], n: &str| param(params, n).is_some_and(|v| !v.trim().is_empty());
    // What one of the parts that are bought lacks.
    let without = |lacks: &dyn Fn(&coppercraft_outjob::Line) -> bool| -> Vec<&coppercraft_outjob::Line> {
        lines.iter().filter(|l| l.fitted && l.in_bom && lacks(l)).copied().collect()
    };
    // The part's own parameters in the base design: the board's when it is on the board, else the schematic's.
    let own_params = |l: &coppercraft_outjob::Line| {
        let c = l.index.map(|i| &*b.components[i]);
        let k = c.map_or_else(|| design.project.sch_components().map(|(_, k)| k).find(|k| k.designator == l.designator), |c| sch_parts.of(c));
        coppercraft_outjob::built_params(&l.designator, c.map_or(&[] as &[coppercraft_model::Param], |c| c.params.as_slice()), k, None)
    };
    // The variant whose field it is when `l` lacks `n`: it fits an alternate, or empties the part's own.
    let lacks_in = |l: &coppercraft_outjob::Line, n: &str| active.filter(|v| v.alternate(&l.designator).is_some() || filled(&own_params(l), n));
    let named = |l: &coppercraft_outjob::Line, n: &str| match lacks_in(l, n) {
        Some(v) => v.alternate(&l.designator).map_or_else(|| format!("{} (emptied in variant {})", l.designator, v.name), |id| format!("{} ({id}, the alternate in variant {})", l.designator, v.name)),
        None => l.designator.clone(),
    };
    // Those are set in the variant, not on the schematic part.
    let fix = |missing: &[&coppercraft_outjob::Line], name: &str, own: &str| {
        let theirs: Vec<_> = missing.iter().filter_map(|l| Some((l, lacks_in(l, name)?))).collect();
        let Some((l, v)) = theirs.first() else { return own.to_string() };
        let set = format!("project.variant.set_param {} for a part the variant changes", json!({"variant": v.name, "designator": sch_name(&l.designator), "name": name, "value": "..."}));
        if theirs.len() == missing.len() { set } else { format!("{own}; {set}") }
    };
    let mut no_mpn = without(&|l| !filled(&l.params, "MPN"));
    no_mpn.sort_by_key(|l| json!(l.designator).to_string());
    checks.push(check("mpn", coppercraft_outjob::missing_mpn_level() == "error", no_mpn.iter().map(|l| json!(named(l, "MPN"))).collect(), &fix(&no_mpn, "MPN", "set an orderable part number: sch.set_param {\"name\": \"MPN\", \"value\": ...} on the schematic part, then pcb.update_from_schematic")));

    let mut seen = HashSet::new();
    let unann: Vec<Value> = coppercraft_connect::top::only(std::borrow::Cow::Borrowed(p)).sch_components().map(|(_, c)| &c.designator).chain(b.components.iter().map(|c| &c.designator)).filter(|d| d.ends_with('?') && seen.insert(d.as_str())).map(|d| json!(d)).collect();
    // JLCPCB matches parts by LCSC number; without one the assembler guesses from value and footprint.
    let jlc = b.fab.as_ref().and_then(|f| f.rules.as_ref()).is_some_and(|r| r.name.to_ascii_lowercase().contains("jlc"));
    // The BOM takes a number from `LCSC Part #` as well.
    let mut no_lcsc = without(&|l| jlc && !filled(&l.params, "LCSC") && !filled(&l.params, "LCSC Part #") && !l.designator.starts_with("FID"));
    no_lcsc.sort_by_key(|l| json!(format!("{}: no LCSC number", l.designator)).to_string());
    checks.push(check("lcsc", false, no_lcsc.iter().map(|l| json!(format!("{}: no LCSC number", named(l, "LCSC")))).collect(), &fix(&no_lcsc, "LCSC", "set the supplier number from jlcpcb.com/parts: sch.set_param {\"name\": \"LCSC\", \"value\": \"C98220\"} on the schematic part, then pcb.update_from_schematic; starter parts get one when placed if a confirmed number is known")));
    checks.push(check("value", false, without(&|l| !filled(&l.params, "Value") && !l.designator.starts_with("FID")).iter().map(|l| json!(format!("{}: no Value or Comment, so its BOM line has nothing to check against", l.designator))).collect(), "sch.set_param {\"name\": \"Value\", \"value\": \"10k\"} (or the part name) on the schematic part, then pcb.update_from_schematic"));
    for kind in ["value_part_number", "alternate_footprint", "only_on_board"] {
        let (details, fix) = bill.findings.iter().find(|f| f.kind == kind).map_or((vec![], ""), |f| (f.details.iter().map(|d| json!(d)).collect(), f.fix.as_str()));
        checks.push(check(kind, false, details, fix));
    }
    checks.push(check("annotated", true, unann, "sch.tools.annotate {}, then pcb.update_from_schematic"));
    // Outputs and assemblers tell parts apart by designator. `?` ones are the check above.
    let mut by_name: BTreeMap<&str, Vec<&pcb::Component>> = BTreeMap::new();
    for c in b.components.iter().map(|c| &**c).filter(|c| !c.designator.is_empty() && !c.designator.ends_with('?')) {
        by_name.entry(&c.designator).or_default().push(c);
    }
    let shared = by_name.iter().filter(|(_, parts)| parts.len() > 1).map(|(d, parts)| {
        let each: Vec<String> = parts.iter().map(|c| format!("id {} at ({:.3}, {:.3}) mm on the {}", c.id.0, to_mm(c.placement.at.x), to_mm(c.placement.at.y), if c.bottom() { "bottom" } else { "top" })).collect();
        json!(format!("{d} is used by {} parts: {}", parts.len(), each.join("; ")))
    });
    checks.push(check("unique_designators", true, shared.collect(), "delete the extra copy: edit.delete {\"items\": [{\"id\": <id>, \"in\": \"board\", \"board\": <board>}]}; if a second part is wanted, add it to the schematic with its own designator and run pcb.update_from_schematic"));

    // Board against schematic: every part present, every pad on the schematic's net, and the
    // value, order fields and DNP the outputs take from the board not left over from before an edit.
    let found = board_match::compare(s, p, b, &parts, &sch_name);
    let whole = absent.is_empty();
    let update = if whole { "pcb.update_from_schematic {}" } else { super::eco::PUT_BACK };
    checks.push(check("board_matches_schematic", true, found.wrong, update));
    checks.push(check("net_names", false, found.names, if !whole { update } else { "Design > Update PCB (pcb.update_from_schematic {}) gives the board's nets the schematic's names" }));
    checks.push(check("parts_on_board", true, off_board(b).into_iter().map(|d| json!(format!("{d} has pads outside the board outline"))).collect(), "pcb.component.place each listed part inside the outline"));
    checks.push(check("courtyards_on_board", false, overhang.iter().map(|x| json!(x.message)).collect(), "move each listed part onto the board (pcb.component.place), or grow the outline; a connector meant to overhang the edge can stay"));
    checks.push(check("copper_on_no_net", false, no_net.iter().map(|x| json!({"message": x.message, "at": x.at, "items": x.items})).collect(), "pcb.set_net to put each listed piece on its net, or edit.delete it; copper drawn for looks can stay"));
    checks.push(check("keepouts", true, keepouts.iter().map(|x| json!(x.message)).collect(), "move the copper out of the keepout, or delete the keepout"));
    // Differential pairs: each routed pair's two lengths against its MatchedLengths tolerance.
    // The verdict is DRC's MatchedLengths check, which also covers net classes.
    let mut pairs = vec![];
    let unmatched: Vec<Value> = lengths.iter().map(|x| json!(x.message)).collect();
    let mut geometry = vec![];
    let rules = coppercraft_drc::world::World::rules_only(b);
    for pr in coppercraft_route::pairs(b) {
        let (lp, ln) = (coppercraft_drc::net_length(b, pr.pos), coppercraft_drc::net_length(b, pr.neg));
        if lp == 0 || ln == 0 {
            continue;
        }
        geometry.extend(coppercraft_route::pair_geometry(&rules, b, &pr).into_iter().map(Value::from));
        let (np, nn) = (b.net_name(pr.pos).unwrap_or("?"), b.net_name(pr.neg).unwrap_or("?"));
        let mut report = json!(coppercraft_route::skew(b, &pr));
        (report["pair"], report["nets"], report["lengths"]) = (json!(pr.name), json!([np, nn]), json!([lp, ln]));
        pairs.push(report);
    }
    checks.push(check("matched_lengths", true, unmatched, "lengthen each listed net to within the tolerance of the longest (route it with a small detour); for a pair, route it again with pcb.route.diff_pair so both run side by side"));
    let not_checked: Vec<Value> = unchecked_lengths.into_iter().map(|u| json!(u.not_checked())).collect();
    checks.push(check("unchecked_lengths", false, not_checked, "rewrite each rule's scope so CopperCraft can evaluate it (rules.set {\"name\": \"...\", \"scope1\": \"InNet('GND')\"}), or give the board what its scope names; for a delay rule give each dielectric a Dk (pcb.stackup.layer); then run design.check again"));
    checks.push(check("diff_pair_geometry", false, geometry, "route the pair again with pcb.route.diff_pair, which uses the DiffPairsRouting width and gap and changes layer through a via pair; or change the rule (rules.set DiffPairsRouting) if the stackup needs other numbers"));

    // Advice that does not block.
    checks.push(check("acute_angles", false, coppercraft_drc::acute_angles(b).iter().map(|x| json!({"message": x.message, "at": x.at})).collect(), "reroute each listed corner so the tracks meet at 90 degrees or more (two 45-degree bends); acid traps can over-etch"));
    checks.push(check("erc_warnings", false, warns.iter().map(|x| json!(format!("{}: {}", x.message, x.fix))).collect(), "run sch.erc for item ids"));
    let unverified: Vec<Value> = b.components.iter().filter(|c| c.footprint.name.to_ascii_lowercase().contains("verify") || c.footprint.description.to_ascii_lowercase().contains("verify")).map(|c| json!(format!("{}: footprint {} is drawn from memory; check it against the datasheet before ordering", c.designator, c.footprint.name))).collect();
    // Parts nobody checked against a datasheet (AGENTS.md rule 6), one line per library part
    // and status: one part's components differ when a footprint was chosen for some of them.
    let mut by_part: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    let mut gone: Vec<Value> = vec![];
    // The active variant's alternates are checked in place of the parts they replace.
    let view = p.active_variant().map(|v| index.view(p, v, None));
    let active = view.as_ref().filter(|v| v.overrides.iter().any(|(_, q)| q.name.eq_ignore_ascii_case("LibReference")));
    let channels = active.map(|_| coppercraft_connect::channels::expand(p).channels_of()).unwrap_or_default();
    for (_, c) in p.sch_components() {
        if let Some(id) = super::choosefp::chosen_id(c).filter(|id| s.footprint_source(id).is_none()) {
            gone.push(json!(format!("{}: its footprint was chosen from `{id}`, which is not in the library; add the library that has it (library.add), or choose another footprint (sch.tools.footprint_manager.set)", c.designator)));
            continue;
        }
        let mut own = vec![c.designator.clone()];
        if let Some(v) = active {
            let names = channels.get(&c.designator).cloned().unwrap_or_else(|| own.clone());
            let (alternates, rest): (Vec<_>, Vec<_>) = names.into_iter().partition(|d| v.alternate(d).is_some());
            if !alternates.is_empty() {
                own = rest;
            }
            for d in alternates {
                let id = v.alternate(&d).unwrap_or_default();
                let status = s.library.get(id).map_or_else(|| v.value(&d, "Verified").unwrap_or("no"), |alt| super::choosefp::alternate_trust(s, c, alt).label());
                if status != "yes" {
                    by_part.entry((format!("{id}, the alternate in variant {}", v.name), status.to_string())).or_default().push(d);
                }
            }
            if own.is_empty() {
                continue;
            }
        }
        let status = match s.library.get(&c.lib_ref) {
            _ if super::choosefp::changed(s, c) => "no".to_string(),
            Some(part) => part.trust().label().to_string(),
            None => param(&c.params, "Verified").unwrap_or("no").to_string(),
        };
        if status != "yes" {
            by_part.entry((c.lib_ref.clone(), status)).or_default().extend(own);
        }
    }
    let unverified_parts: Vec<Value> = gone.into_iter().chain(by_part.into_iter().map(|((id, status), ds)| json!(format!("{} ({id}) is {}: check its pins and footprint against the manufacturer datasheet",
        ds.join(", "), if status == "reference-checked" { "reference-checked only (compared with KiCad's library, not the datasheet)" } else { "unverified" })))).collect();
    checks.push(check("unverified_parts", false, unverified_parts, "read the datasheet, then library.verify {part, by, notes} on a project part (library.create_part makes one from a built-in); parts with no datasheet URL need `datasheet` first"));
    checks.push(check("designators", false, super::silk::crowded(b), "pcb.silk.tidy {} moves each designator to where it can be read (one placed by hand only when `designators` names it), or pcb.text.move one by hand"));
    checks.push(check("edge_connectors", false, if panel.is_null() { edge_connectors(b) } else { vec![] }, "pcb.component.place the connector so its footprint's board edge mark (Mechanical 14), or the front of its body when it has none, is on the board outline; rotate it so the mouth faces out"));
    checks.push(check("unverified_footprints", false, unverified, "compare the land pattern with the manufacturer datasheet"));
    if b.components.is_empty() {
        checks.push(check("empty", false, vec![json!("the board has no components")], "pcb.update_from_schematic {}"));
    }

    // Against the rules in force, when they came from a fab rules template.
    let fab = super::templates::capability(b);
    if let Some((_, fails)) = &fab {
        checks.push(check("fab", true, fails.clone(), "fix each item, or import another fab's rules with project.add_template"));
    }
    if !panel.is_null() {
        checks.push(check("panel", true, panel_fails, "change rows, cols or rails (pcb.panel.auto again), or move the listed copper in from the V-scores"));
    }
    checks.iter_mut().for_each(|c| c.cut(limit));
    let ready = checks.iter().all(|c| c.ok || !c.blocking);
    let failing: Vec<&str> = checks.iter().filter(|c| !c.ok && c.blocking).map(|c| c.name).collect();
    let size = if b.outline.is_empty() { Value::Null } else {
        let r = coppercraft_model::panel::outline_box(b);
        json!({"width_mm": to_mm(r.width()), "height_mm": to_mm(r.height())})
    };
    let no_3d_model = b.components.iter().filter(|c| coppercraft_3d::bodies::no_model(c)).map(|c| c.designator.clone()).collect();
    Ok(DesignCheck { ready, failing, board: json!({"name": b.name, "size": size, "components": b.components.len(), "copper_layers": b.stack.copper_count()}), fab: fab.map(|(v, _)| v), panel, diff_pairs: pairs, no_3d_model, checks })
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::sch::{self, PinType};
    use serde_json::json;

    fn kinds(v: &serde_json::Value) -> Vec<String> {
        v["violations"].as_array().unwrap().iter().map(|x| x["kind"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn no_erc_on_a_blanket_edge_waives_only_the_pins_inside() {
        use super::{Project, erc};
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (name, x) in [("R1", "1600mil"), ("R2", "3600mil")] {
            s.run("sch.place.part", json!({
                "sheet": 0, "at": [x, "1500mil"], "part": "RES-0603", "designator": name,
            })).unwrap();
        }
        s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": ["1000mil", "1000mil"], "b": ["2200mil", "2000mil"]})).unwrap();
        let has_unconnected = |designator: &str, project: &Project| erc(project).iter().any(|violation| {
            violation.kind == "unconnected_pin" && violation.items.iter().any(|item| {
                item.pin.as_deref().and_then(|pin| pin.rsplit_once('.')).is_some_and(|(name, _)| name == designator)
            })
        });
        assert!(!has_unconnected("R1", &s.project), "a passive pin may be left open unless the project says otherwise");
        s.run("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "Error"})).unwrap();
        assert!(has_unconnected("R1", &s.project));
        assert!(has_unconnected("R2", &s.project));
        s.run("sch.place.no_erc", json!({"sheet": 0, "at": ["1000mil", "1500mil"]})).unwrap();
        assert!(!has_unconnected("R1", &s.project));
        assert!(has_unconnected("R2", &s.project));
    }

    #[test]
    fn specific_no_erc_only_waives_its_selected_rule_and_location() {
        use coppercraft_model::geom::mil;

        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (designator, at) in [("R1", "1600mil"), ("R2", "3600mil")] {
            s.run("sch.place.part", json!({
                "sheet": 0, "at": [at, "1500mil"], "part": "RES-0603", "designator": designator,
            })).unwrap();
            let pins = s.run("inspect.pins", json!({"designator": designator})).unwrap();
            let at = &pins["pins"].as_array().unwrap().iter().find(|p| p["pin"] == "1").unwrap()["at"];
            let (x, y) = (at["x"].as_i64().unwrap(), at["y"].as_i64().unwrap());
            s.run("sch.place.wire", json!({
                "sheet": 0, "points": [[x - mil(200.0), y], [x + mil(600.0), y]],
            })).unwrap();
        }
        s.run("sch.place.part", json!({"sheet": 0, "at": ["1600mil", "3500mil"], "part": "RES-0603", "designator": "R3"})).unwrap();
        s.run("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "Warning"})).unwrap();
        let has = |s: &Session, kind: &str, name: &str| super::erc(&s.project).iter().any(|v| {
            v.kind == kind && v.items.iter().any(|r| r.pin.as_deref() == Some(name))
        });
        assert!(has(&s, "unconnected_pin", "R3.1"));
        assert!(has(&s, "wire_through_pin", "R1.1"));
        assert!(has(&s, "wire_through_pin", "R2.1"));
        assert!(s.run("sch.place.no_erc", json!({"pin": "R1.1", "violation": "duplicate_designator"})).is_err());

        s.run("sch.place.no_erc", json!({"pin": "R3.1", "violation": "unconnected_pin"})).unwrap();
        assert!(!has(&s, "unconnected_pin", "R3.1"));
        assert!(has(&s, "unconnected_pin", "R3.2"));
        assert!(has(&s, "wire_through_pin", "R1.1"));

        s.run("sch.place.directives.blanket", json!({
            "sheet": 0, "a": ["1000mil", "1000mil"], "b": ["2200mil", "2000mil"],
        })).unwrap();
        s.run("sch.place.no_erc", json!({
            "sheet": 0, "at": ["1000mil", "1500mil"], "violation": "wire_through_pin",
        })).unwrap();
        assert!(!has(&s, "wire_through_pin", "R1.1"));
        assert!(has(&s, "wire_through_pin", "R2.1"));
        assert!(has(&s, "unconnected_pin", "R3.2"));
    }

    /// A wire joins every pin it crosses along its length; ERC names the parts it runs right across.
    #[test]
    fn wire_through_pin_along_long_and_diagonal_wires() {
        use coppercraft_model::geom::mil;
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        let mut ends = vec![];
        for (designator, x, y) in [("R1", 20000.0, 2000.0), ("R2", 40000.0, 2000.0), ("R3", 6000.0, 20000.0)] {
            s.run("sch.place.part", json!({"sheet": 0, "at": [mil(x), mil(y)], "part": "RES-0603", "designator": designator})).unwrap();
            let pins = s.run("inspect.pins", json!({"designator": designator})).unwrap();
            let at = &pins["pins"].as_array().unwrap().iter().find(|p| p["pin"] == "1").unwrap()["at"];
            ends.push((at["x"].as_i64().unwrap(), at["y"].as_i64().unwrap()));
        }
        // A long horizontal wire through both pins of R1 and R2, and a diagonal one through R3.1.
        let (r1, r3) = (ends[0], ends[2]);
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[r1.0 - mil(15000.0), r1.1], [ends[1].0 + mil(500.0), r1.1]]})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[r3.0 - mil(3000.0), r3.1 - mil(3000.0)], [r3.0 + mil(3000.0), r3.1 + mil(3000.0)]]})).unwrap();
        s.run("sch.place.power_port", json!({"sheet": 0, "at": [r3.0 - mil(3000.0), r3.1 - mil(3000.0)], "net": "DIAG"})).unwrap();
        let through: Vec<String> = super::erc(&s.project).into_iter().filter(|v| v.kind == "wire_through_pin").filter_map(|v| v.items.iter().find_map(|r| r.pin.clone())).collect();
        assert_eq!(through, ["R1.1", "R2.1"]);
        let nets = coppercraft_connect::netlist(&s.project);
        assert!(nets.net_of("R1", "2").is_some() && nets.net_of("R1", "2") == nets.net_of("R2", "2"));
        assert_eq!((nets.net_of("R3", "1"), nets.net_of("R3", "2")), (Some("DIAG"), None));
    }

    #[test]
    fn a_specific_waiver_preserves_other_conflicts_on_the_same_net() {
        let mut s = crate::session();
        for (sheet, name) in [(0, "First"), (1, "Second"), (2, "Third")] {
            s.run("sch.sheet.add", json!({"name": name})).unwrap();
            s.run("sch.place.part", json!({
                "sheet": sheet, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": format!("R{}", sheet + 1),
            })).unwrap();
            s.run("sch.place.net_label", json!({"sheet": sheet, "at": ["800mil", "1000mil"], "text": "NET"})).unwrap();
        }
        let set_pin = |s: &mut Session, sheet: usize, kind| {
            let sch::Kind::Component(part) = &mut s.project.sheets[sheet].items[0].kind else { panic!("missing part") };
            part.symbol.pins.iter_mut().find(|pin| pin.number == "1").unwrap().electrical = kind;
        };
        let pins = |s: &Session, kind| super::erc(&s.project).into_iter().find(|v| v.kind == kind)
            .map(|v| v.items.into_iter().filter_map(|item| item.pin).collect::<Vec<_>>()).unwrap_or_default();
        for sheet in 0..3 {
            set_pin(&mut s, sheet, PinType::Output);
        }
        s.run("sch.place.no_erc", json!({"pin": "R1.1", "violation": "output_conflict"})).unwrap();
        assert_eq!(pins(&s, "output_conflict"), ["R2.1", "R3.1"]);

        set_pin(&mut s, 2, PinType::Power);
        s.run("sch.erc.set_matrix", json!({"a": "Output", "b": "Power", "level": "Error"})).unwrap();
        s.run("sch.place.no_erc", json!({"pin": "R1.1", "violation": "pin_conflict"})).unwrap();
        assert_eq!(pins(&s, "pin_conflict"), ["R2.1", "R3.1"]);

        for sheet in 0..3 {
            set_pin(&mut s, sheet, PinType::Input);
        }
        s.run("sch.place.no_erc", json!({"pin": "R1.1", "violation": "undriven_input"})).unwrap();
        assert_eq!(pins(&s, "undriven_input"), ["R2.1", "R3.1"]);
        set_pin(&mut s, 0, PinType::Output);
        assert!(pins(&s, "undriven_input").is_empty());
    }

    #[test]
    fn erc_levels_and_the_connection_matrix_come_from_the_project() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"]})).unwrap();
        let sev = |s: &mut Session, kind: &str| s.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap().iter().find(|x| x["kind"] == kind).map(|x| x["severity"].as_str().unwrap().to_string());
        assert_eq!(sev(&mut s, "unannotated").as_deref(), Some("warning"));
        s.run("sch.erc.set_level", json!({"kind": "unannotated", "level": "Error"})).unwrap();
        assert_eq!(sev(&mut s, "unannotated").as_deref(), Some("error"));
        s.run("sch.erc.set_level", json!({"kind": "unannotated", "level": "Fatal Error"})).unwrap();
        assert_eq!(sev(&mut s, "unannotated").as_deref(), Some("fatal"));
        s.run("sch.erc.set_level", json!({"kind": "unannotated", "level": "No Report"})).unwrap();
        assert_eq!(sev(&mut s, "unannotated"), None);
        assert!(s.run("sch.erc.set_level", json!({"kind": "unannotated", "level": "loud"})).is_err());
        let m = s.run("sch.erc.options", json!({})).unwrap();
        assert_eq!(m["matrix"][2], "NWEENEEEEENEWNEEWN");
        s.run("sch.erc.set_matrix", json!({"a": "Output", "b": "Power", "level": "No Report"})).unwrap();
        let m = s.run("sch.erc.options", json!({})).unwrap();
        assert_eq!(m["matrix"][2], "NWEENEENEENEWNEEWN");
        assert_eq!(m["matrix"][7].as_str(), Some("NNNENEENNEEENNEENW"), "{m}");
        assert_eq!(m["levels"]["unannotated"], "No Report");
        assert!(s.run("sch.erc.set_matrix", json!({"a": "Nope", "b": "Power", "level": "Error"})).is_err());
    }

    #[test]
    fn the_matrix_severity_is_applied_to_connected_outputs_and_blocks_fab_when_fatal() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        for (designator, x) in [("R1", "1000mil"), ("R2", "2000mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": designator})).unwrap();
        }
        s.run("sch.connect", json!({"from": "R1.2", "to": "R2.1"})).unwrap();
        for item in &mut s.project.sheets[0].items {
            let sch::Kind::Component(c) = &mut item.kind else { continue };
            let pin = if c.designator == "R1" { "2" } else { "1" };
            c.symbol.pins.iter_mut().find(|p| p.number == pin).unwrap().electrical = PinType::Output;
        }
        s.run("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "No Report"})).unwrap();

        for (level, code, errors) in [("Warning", "warning", 0), ("Fatal Error", "fatal", 1)] {
            s.run("sch.erc.set_matrix", json!({"a": "Output", "b": "Output", "level": level})).unwrap();
            let erc = s.run("sch.erc", json!({})).unwrap();
            let row = erc["violations"].as_array().unwrap().iter().find(|r| r["kind"] == "output_conflict").unwrap();
            assert_eq!(row["severity"], code);
            assert_eq!(erc["errors"], errors);
            let design = s.run("design.check", json!({})).unwrap();
            let check = design["checks"].as_array().unwrap().iter().find(|r| r["name"] == "erc").unwrap();
            assert_eq!(check["count"], errors);
        }
        s.run("sch.erc.set_matrix", json!({"a": "Output", "b": "Output", "level": "No Report"})).unwrap();
        assert!(!kinds(&s.run("sch.erc", json!({})).unwrap()).contains(&"output_conflict".to_string()));

        let r2 = s.project.sheets[0].items.iter_mut().find_map(|item| match &mut item.kind {
            sch::Kind::Component(c) if c.designator == "R2" => Some(c),
            _ => None,
        }).unwrap();
        r2.symbol.pins.iter_mut().find(|p| p.number == "1").unwrap().electrical = PinType::Power;
        s.run("sch.erc.set_matrix", json!({"a": "Output", "b": "Power", "level": "Fatal Error"})).unwrap();
        let erc = s.run("sch.erc", json!({})).unwrap();
        let row = erc["violations"].as_array().unwrap().iter().find(|r| r["kind"] == "pin_conflict").unwrap();
        assert_eq!(row["severity"], "fatal");
    }

    #[test]
    fn a_power_output_sources_supply_pins_and_clashes_with_other_outputs() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "at": ["2000mil", "3000mil"], "part": "AP2112K-3.3TRG1", "designator": "U1"})).unwrap();
        for (designator, x) in [("R1", "4000mil"), ("R2", "5000mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "at": [x, "2000mil"], "part": "RES-0603", "designator": designator})).unwrap();
        }
        let set = |s: &mut Session, designator: &str, kind: PinType| {
            let c = s.project.sheets[0].items.iter_mut().find_map(|i| match &mut i.kind {
                sch::Kind::Component(c) if c.designator == designator => Some(c),
                _ => None,
            }).unwrap();
            c.symbol.pins.iter_mut().find(|p| p.number == "1").unwrap().electrical = kind;
        };
        set(&mut s, "R1", PinType::Power);
        s.run("sch.connect", json!({"from": "U1.5", "to": "R1.1"})).unwrap();
        let found = |s: &mut Session| kinds(&s.run("sch.erc", json!({})).unwrap());
        // No power port on the net: the regulator output alone sources it.
        let k = found(&mut s);
        assert!(!k.iter().any(|k| k == "pin_conflict" || k == "power_without_source"), "{k:?}");

        s.run("sch.connect", json!({"from": "R2.1", "to": "R1.1"})).unwrap();
        for other in [PinType::Output, PinType::PowerOutput] {
            set(&mut s, "R2", other);
            let erc = s.run("sch.erc", json!({})).unwrap();
            let row = erc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "pin_conflict").unwrap();
            assert_eq!(row["severity"], "error", "{other:?}");
        }
        s.run("sch.erc.set_matrix", json!({"a": "Power Output", "b": "Power Output", "level": "No Report"})).unwrap();
        assert!(!found(&mut s).iter().any(|k| k == "pin_conflict"));
        let o = s.run("sch.erc.options", json!({})).unwrap();
        assert_eq!((&o["types"][8], &o["types"][17]), (&json!("Power Output Pin"), &json!("Unconnected")));
        let rows = o["matrix"].as_array().unwrap();
        assert!(rows.len() == 18 && rows.iter().all(|r| r.as_str().unwrap().len() == 18), "{o}");
        assert_eq!(&rows[8].as_str().unwrap()[8..9], "N", "the cell just changed");
    }

    #[test]
    fn only_supply_outputs_of_one_symbol_may_share_a_net() {
        for kind in [PinType::Output, PinType::PowerOutput] {
            let mut s = crate::session();
            s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
            for (designator, x) in [("R1", "2000mil"), ("R2", "4000mil")] {
                s.run("sch.place.part", json!({"sheet": 0, "at": [x, "2000mil"], "part": "RES-0603", "designator": designator})).unwrap();
                let c = s.project.sheets[0].items.iter_mut().find_map(|i| match &mut i.kind {
                    sch::Kind::Component(c) if c.designator == designator => Some(c),
                    _ => None,
                }).unwrap();
                c.symbol.pins.iter_mut().for_each(|p| p.electrical = kind);
            }
            let clashes = |s: &mut Session| kinds(&s.run("sch.erc", json!({})).unwrap()).iter().filter(|k| *k == "pin_conflict" || *k == "output_conflict").count();
            s.run("sch.connect", json!({"from": "R1.1", "to": "R1.2"})).unwrap();
            assert_eq!(clashes(&mut s), usize::from(kind == PinType::Output), "{kind:?}");
            s.run("sch.connect", json!({"from": "R2.1", "to": "R1.1"})).unwrap();
            assert_eq!(clashes(&mut s), 1, "{kind:?}");
        }
    }

    #[test]
    fn outputs_of_two_units_of_one_part_still_clash() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (unit, x) in [(1, "2000mil"), (2, "4000mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "at": [x, "2000mil"], "part": "LM358DR", "designator": "U1", "unit": unit})).unwrap();
        }
        s.run("sch.connect", json!({"from": "U1.1", "to": "U1.7"})).unwrap();
        assert!(kinds(&s.run("sch.erc", json!({})).unwrap()).iter().any(|k| k == "output_conflict"));
    }

    #[test]
    fn erc_resolves_sources_by_compiled_net_for_local_power_ports() {
        let mut session = crate::session();
        for (sheet, name, designator) in [(0, "A", "R1"), (1, "B", "R2")] {
            session.run("sch.sheet.add", json!({"name": name})).unwrap();
            session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": designator})).unwrap();
            let sch::Kind::Component(component) = &mut session.project.sheets[sheet].items[0].kind else { unreachable!() };
            component.symbol.pins.iter_mut().find(|pin| pin.number == "1").unwrap().electrical = PinType::Power;
            session.run("sch.place.power_port", json!({"sheet": sheet, "at": ["800mil", "1000mil"], "net": "VCC"})).unwrap();
        }
        session.run("sch.set_net_scope", json!({"scope": "Strict Hierarchical"})).unwrap();
        assert!(!kinds(&session.run("sch.erc", json!({})).unwrap()).iter().any(|kind| kind == "power_without_source"));

        session.project.sheets[1].items.retain(|item| !matches!(item.kind, sch::Kind::PowerPort(_)));
        session.run("sch.place.net_label", json!({"sheet": 1, "at": ["800mil", "1000mil"], "text": "VCC"})).unwrap();
        let report = session.run("sch.erc", json!({})).unwrap();
        let warnings: Vec<_> = report["violations"].as_array().unwrap().iter()
            .filter(|result| result["kind"] == "power_without_source")
            .collect();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0]["items"][0]["sheet"], 1);
    }

    #[test]
    fn erc_finds_the_usual_mistakes() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        let second = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap()["id"].clone();
        // Placing a second R1 is refused, so make the duplicate by renaming.
        s.run("sch.set_param", json!({"sheet": 0, "id": second, "name": "Designator", "value": "R1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "CAP-0603", "at": ["1000mil", "2000mil"]})).unwrap();
        s.run("sch.place.power_port", json!({"sheet": 0, "at": ["1300mil", "2000mil"], "net": "VCC"})).unwrap();
        s.run("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "Warning"})).unwrap();
        let v = s.run("sch.erc", json!({})).unwrap();
        let un = v["violations"].as_array().unwrap().iter().find(|x| x["kind"] == "unannotated").unwrap();
        assert_eq!(un["objects"][0].as_str().unwrap_or(""), "Component C? on A", "{un}");
        let k = kinds(&v);
        assert!(k.contains(&"duplicate_designator".into()) && k.contains(&"unannotated".into()) && k.contains(&"unconnected_pin".into()), "{k:?}");
        // Every violation says how to fix it.
        assert!(v["violations"].as_array().unwrap().iter().all(|x| !x["fix"].as_str().unwrap().is_empty()));
        s.run("sch.set_param", json!({"sheet": 0, "id": second, "name": "Designator", "value": "R?"})).unwrap();
        s.run("sch.tools.annotate", json!({})).unwrap();
        let k = kinds(&s.run("sch.erc", json!({})).unwrap());
        assert!(!k.contains(&"unannotated".into()) && !k.contains(&"duplicate_designator".into()), "{k:?}");
        // A single pin on a named net, then marked deliberately unused.
        s.run("sch.erc.set_level", json!({"kind": "single_pin_net", "level": "Warning"})).unwrap();
        let pins = s.run("inspect.pins", json!({"designator": "C1"})).unwrap();
        let at = pins["pins"].as_array().unwrap().iter().find(|p| p["pin"] == "1").unwrap()["at"].clone();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [at["x"].clone(), at["y"].clone()], "text": "LONELY"})).unwrap();
        let v = s.run("sch.erc", json!({})).unwrap();
        let single: Vec<_> = v["violations"].as_array().unwrap().iter().filter(|x| x["kind"] == "single_pin_net").collect();
        assert_eq!(single.len(), 1, "{v}");
        assert!(single[0]["message"].as_str().unwrap().contains("LONELY"), "{v}");
        let before = v["count"].as_u64().unwrap();
        s.run("sch.place.no_erc", json!({"pin": "C1.1"})).unwrap();
        let after = s.run("sch.erc", json!({})).unwrap();
        assert_eq!(after["count"].as_u64().unwrap(), before - 1, "{after}");
        assert!(!after["violations"].as_array().unwrap().iter().any(|x| x["kind"] == "single_pin_net"), "{after}");
        assert!(s.run("sch.place.no_erc", json!({"pin": "Q9.1"})).unwrap_err().to_string().contains("Q9.1"));
    }

    #[test]
    fn design_check_says_what_is_missing() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let v = s.run("design.check", json!({})).unwrap();
        assert_eq!(v["ready"], false);
        assert!(v["failing"].as_array().unwrap().contains(&json!("outline")));
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["30mm", "5mm"], "designator": "R1"})).unwrap();
        s.run("pcb.place.keepout", json!({"a": ["1mm", "1mm"], "b": ["5mm", "5mm"]})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["2mm", "2mm"], ["10mm", "2mm"]], "width": "0.25mm"})).unwrap();
        let v = s.run("design.check", json!({})).unwrap();
        let failing: Vec<&str> = v["failing"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        for want in ["parts_on_board", "keepouts", "board_matches_schematic"] {
            assert!(failing.contains(&want), "{want} not in {failing:?}");
        }
        assert!(!failing.contains(&"outline"));
    }

    #[test]
    fn a_missing_part_number_warns_in_the_design_check_like_in_the_bom() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.set_param", json!({"designator": "R1", "name": "MPN", "value": ""})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let check = s.run("design.check", json!({"board": 0})).unwrap();
        let mpn = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "mpn").unwrap();
        assert_eq!((mpn["ok"].clone(), mpn["blocking"].clone()), (json!(false), json!(false)), "{mpn}");
        let bill = s.run("reports.bill_of_materials", json!({})).unwrap();
        let problem = bill["problems"].as_array().unwrap().iter().find(|p| p["kind"] == "no_part_number").unwrap();
        assert_eq!(problem["severity"], coppercraft_outjob::missing_mpn_level(), "{problem}");
        assert_eq!(coppercraft_outjob::missing_mpn_level(), "warning");
        assert!(mpn["title"].as_str().unwrap().contains("R1") && !mpn["advice"].as_str().unwrap().is_empty(), "{mpn}");
    }

    #[test]
    fn annotated_check_counts_each_unannotated_designator_once() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"]})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "CAP-0603", "at": ["2000mil", "1000mil"]})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["10mm", "10mm"]})).unwrap();
        let v = s.run("design.check", json!({})).unwrap();
        let c = v["checks"].as_array().unwrap().iter().find(|c| c["name"] == "annotated").unwrap();
        assert_eq!((c["count"].as_u64(), c["ok"].clone()), (Some(2), json!(false)), "{c}");
        let details: Vec<&str> = c["details"].as_array().unwrap().iter().map(|d| d.as_str().unwrap()).collect();
        assert_eq!(details, ["R?", "C?"], "{c}");
    }

    #[test]
    fn design_check_ignores_compile_masked_parts_missing_from_the_board() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["4000mil", "1000mil"], "designator": "R2"})).unwrap();
        let mask = s.run("sch.place.directives.compile_mask", json!({"sheet": 0, "a": ["3600mil", "500mil"], "b": ["4400mil", "1500mil"]})).unwrap();
        assert_eq!(mask["parts"], json!(["R2"]), "{mask}");
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "20mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        assert!(!s.project.boards[0].components.iter().any(|c| c.designator == "R2"));
        let v = s.run("design.check", json!({"board": 0})).unwrap();
        let c = v["checks"].as_array().unwrap().iter().find(|c| c["name"] == "board_matches_schematic").unwrap();
        assert_eq!((c["ok"].clone(), c["count"].clone()), (json!(true), json!(0)), "{c}");
    }

    #[test]
    fn design_check_says_how_many_problems_it_left_out_and_lists_them_when_asked() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        for i in 0..60 {
            s.run("sch.place.part", json!({"sheet": 0, "at": [format!("{}mil", 1000 * (i % 10)), format!("{}mil", 1000 * (i / 10))], "part": "RES-0603", "designator": format!("R{}", i + 1)})).unwrap();
        }
        // Every part is missing from the board.
        let mut look = |params: serde_json::Value| s.run("design.check", params).unwrap()["checks"].as_array().unwrap().iter().find(|c| c["name"] == "board_matches_schematic").unwrap().clone();
        let listed = |c: &serde_json::Value| c["details"].as_array().unwrap().len();
        let c = look(json!({}));
        assert_eq!((c["count"].as_u64(), listed(&c)), (Some(60), 50), "{c}");
        let more = c["more"].as_str().unwrap();
        assert!(more.starts_with("10 more") && more.contains("\"limit\": 0") && more.contains("60"), "{more}");
        let all = look(json!({"limit": 0}));
        assert_eq!((all["count"].as_u64(), listed(&all)), (Some(60), 60), "{all}");
        assert!(all.get("more").is_none(), "{all}");
        assert_eq!(c["details"].as_array().unwrap()[..], all["details"].as_array().unwrap()[..50], "the same order");
        assert_eq!(listed(&look(json!({"limit": 3}))), 3);
        assert!(look(json!({"limit": 60})).get("more").is_none());
    }

    #[test]
    fn design_check_names_both_parts_that_share_a_designator() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "20mm"]})).unwrap();
        let id = s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["8mm", "10mm"], "designator": "R1"})).unwrap()["id"].clone();
        let unique = |s: &mut Session| s.run("design.check", json!({})).unwrap()["checks"].as_array().unwrap().iter().find(|c| c["name"] == "unique_designators").unwrap().clone();
        assert_eq!(unique(&mut s)["ok"], true);
        let copy = s.run("edit.copy", json!({"items": [{"id": id, "in": "board", "board": 0}]})).unwrap();
        s.run("edit.paste_special", json!({"at": ["28mm", "10mm"], "board": 0, "clipboard": copy["clipboard"], "keep_designators": true})).unwrap();
        let c = unique(&mut s);
        let said = c["details"][0].as_str().unwrap();
        assert!(c["blocking"] == true && c["count"] == 1 && said.starts_with("R1 is used by 2 parts") && said.contains("(8.000, 10.000) mm") && said.contains("(28.000, 10.000) mm"), "{c}");
    }

    #[test]
    fn design_check_reports_each_status_of_one_part_on_its_own_line() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (d, x) in [("R1", "0mil"), ("R2", "1000mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, 0], "designator": d})).unwrap();
        }
        s.library.parts.iter_mut().find(|p| p.id == "RES-0603").unwrap().checked_against = "KiCad".into();
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R2"], "footprint": "RES-0805"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let said = |s: &mut Session| s.run("design.check", json!({})).unwrap()["checks"].as_array().unwrap().iter().find(|c| c["name"] == "unverified_parts").unwrap().to_string();
        let v = said(&mut s);
        assert!(v.contains("R1 (RES-0603) is reference-checked") && v.contains("R2 (RES-0603) is unverified"), "{v}");
        s.library.parts.retain(|p| p.id != "RES-0805");
        let v = said(&mut s);
        assert!(v.contains("R2: its footprint was chosen from `RES-0805`, which is not in the library; add the library that has it (library.add), or choose another footprint (sch.tools.footprint_manager.set)"), "{v}");
        assert!(!v.contains("R2 (RES-0603)"), "{v}");
    }

    /// The USB-C LED board example builds from commands alone, is ready to order, and its
    /// outputs carry grouped BOM lines with MPNs and the mounting holes in the NPTH drill file.
    #[test]
    fn usb_led_board_example_is_ready() {
        let script: serde_json::Value = serde_json::from_str(include_str!("../../../../examples/usb_led_board.json")).unwrap();
        // The script saves into the working folder; here it saves into a scratch folder instead.
        let dir = std::env::temp_dir().join(format!("coppercraft-usb-led-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut steps: Vec<serde_json::Value> = script.as_array().unwrap().clone();
        for c in steps.iter_mut().filter(|c| c["command"] == "project.save") {
            c["params"]["path"] = json!(dir.join("usb_led_board.ccprj"));
        }
        let at = steps.iter().position(|c| c["command"] == "project.save").unwrap();
        let mut s = crate::session();
        s.run_script(&serde_json::Value::Array(steps[..at].to_vec())).unwrap();
        let r = s.run("design.check", json!({"board": 0})).unwrap();
        assert_eq!(r["ready"], true, "{r:#}");
        assert_eq!(r["fab"], "meets the JLCPCB 2-layer rules (https://jlcpcb.com/capabilities/pcb-capabilities checked 2026-12-20)", "{r:#}");
        let crowded = r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "designators").unwrap();
        assert_eq!(crowded["count"], 0, "{crowded}");
        let lcsc = r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "lcsc").unwrap();
        assert_eq!(lcsc["count"], 0, "{lcsc}");
        let value = r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "value").unwrap();
        assert_eq!(value["count"], 0, "{value}");
        assert_eq!(value["blocking"], false, "{value}");
        s.run_script(&serde_json::Value::Array(steps[at..].to_vec())).unwrap();
        let files: Vec<std::path::PathBuf> = walk(&dir.join("Project Outputs"));
        let bom = std::fs::read_to_string(files.iter().find(|f| f.to_string_lossy().ends_with("BOM-JLCPCB.csv")).unwrap()).unwrap();
        assert!(bom.starts_with("Comment,Designator,Footprint,LCSC Part #\n"), "{bom}");
        assert!(bom.contains("5.1k,\"R1, R2\",R_0603_1608Metric,"), "{bom}");
        let cpl = std::fs::read_to_string(files.iter().find(|f| f.to_string_lossy().ends_with("CPL-JLCPCB.csv")).unwrap()).unwrap();
        assert!(cpl.starts_with("Designator,Mid X,Mid Y,Layer,Rotation\n"), "{cpl}");
        // Parts carry confirmed LCSC numbers (5.1k 0603 is Yageo RC0603FR-075K1L), and the check lists none missing for them.
        assert!(bom.contains("5.1k,\"R1, R2\",R_0603_1608Metric,C105580\n"), "{bom}");
        assert!(bom.contains("\n3.3V,U1,SOT-23-5,C51118\n"), "{bom}");
        // CPL: JLCPCB's sample columns, millimetres, the SOT-23-5 regulator turned 270 from its footprint's zero and
        // every rotation a multiple of 90 here.
        let row = |d: &str| -> Vec<String> { cpl.lines().find(|l| l.starts_with(&format!("{d},"))).unwrap_or_else(|| panic!("no {d} in {cpl}")).split(',').map(String::from).collect() };
        let board = &s.project.boards[0];
        let u1 = board.components.iter().find(|c| c.designator == "U1").unwrap();
        let want = ((u1.placement.rotation + 270.0).rem_euclid(360.0) as i64).to_string();
        assert_eq!(row("U1")[4].trim_end_matches(".00"), want, "{cpl}");
        let j1 = board.components.iter().find(|c| c.designator == "J1").unwrap();
        assert_eq!(row("J1")[4].trim_end_matches(".00"), ((j1.placement.rotation + 180.0).rem_euclid(360.0) as i64).to_string(), "J1 {} {cpl}", j1.footprint.name);
        let r1 = board.components.iter().find(|c| c.designator == "R1").unwrap();
        assert_eq!(row("R1")[4].trim_end_matches(".00"), (r1.placement.rotation.rem_euclid(360.0) as i64).to_string(), "{cpl}");
        assert!(cpl.lines().skip(1).all(|l| l.split(',').nth(3).is_some_and(|x| x == "Top" || x == "Bottom")), "{cpl}");
        let zip = files.iter().find(|f| f.extension().is_some_and(|e| e == "zip")).unwrap();
        fab_zip_is_sound(&std::fs::read(zip).unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The checks a fab's CAM would make on the zip: every file is complete, the outline is one
    /// closed loop, and every plated hole lands on a pad on both outer layers.
    fn fab_zip_is_sound(bytes: &[u8]) {
        use std::io::Read;
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut files = std::collections::BTreeMap::new();
        for i in 0..z.len() {
            let mut f = z.by_index(i).unwrap();
            let mut s = String::new();
            f.read_to_string(&mut s).unwrap();
            files.insert(f.name().unwrap().to_string(), s);
        }
        let get = |suffix: &str| files.iter().find(|(n, _)| n.ends_with(suffix)).map(|(_, s)| s.as_str()).unwrap_or_else(|| panic!("no {suffix} in {:?}", files.keys()));
        for (name, text) in files.iter().filter(|(n, _)| n.ends_with(".gbr")) {
            assert!(text.contains("%FSLAX46Y46*%") && text.contains("%MOMM*%") && text.trim_end().ends_with("M02*"), "{name} is incomplete");
        }
        for name in ["-PTH.drl", "-NPTH.drl"] {
            assert!(get(name).trim_end().ends_with("M30"), "{name} is incomplete");
        }
        // Gerber X/Y are modal and, at 4.6 in mm, already nanometres.
        type Op = (char, (i64, i64), (i64, i64));
        let ops = |text: &str| -> Vec<Op> {
            let (mut cur, mut out) = ((0i64, 0i64), vec![]);
            for line in text.lines().filter(|l| !l.starts_with('%')) {
                let Some(d) = ["D01*", "D02*", "D03*"].iter().find(|d| line.ends_with(*d)) else { continue };
                let num = |k: char| line.find(k).map(|i| line[i + 1..].chars().take_while(|c| *c == '-' || c.is_ascii_digit()).collect::<String>().parse::<i64>().unwrap());
                let next = (num('X').unwrap_or(cur.0), num('Y').unwrap_or(cur.1));
                out.push((d.as_bytes()[2] as char, cur, next));
                cur = next;
            }
            out
        };
        let mut degree = std::collections::HashMap::new();
        let edges: Vec<_> = ops(get("Edge_Cuts.gbr")).into_iter().filter(|o| o.0 == '1').collect();
        assert!(edges.len() >= 4, "the outline has {} segments", edges.len());
        for (_, a, b) in &edges {
            *degree.entry(*a).or_insert(0) += 1;
            *degree.entry(*b).or_insert(0) += 1;
        }
        assert!(degree.values().all(|d| *d == 2), "the outline is not one closed loop: {degree:?}");
        let mut visited = std::collections::HashSet::new();
        let mut todo = vec![edges[0].1];
        while let Some(p) = todo.pop() {
            for (i, (_, a, b)) in edges.iter().enumerate() {
                if !visited.contains(&i) && (*a == p || *b == p) {
                    visited.insert(i);
                    todo.push(if *a == p { *b } else { *a });
                }
            }
        }
        assert_eq!(visited.len(), edges.len(), "the outline is not one closed loop: {} of {} segments connected", visited.len(), edges.len());
        let flashes = |suffix: &str| -> Vec<(i64, i64)> { ops(get(suffix)).into_iter().filter(|o| o.0 == '3').map(|o| o.2).collect() };
        let (top, bottom) = (flashes("F_Cu.gbr"), flashes("B_Cu.gbr"));
        let mm = |s: &str| (s.parse::<f64>().unwrap() * 1e6).round() as i64;
        let mut hits = 0;
        let mut start: Option<(i64, i64)> = None;
        for line in get("-PTH.drl").lines().filter(|l| l.starts_with('X') || l.starts_with("G00") || l.starts_with("G01")) {
            // A routed slot (`G00` to its start, `G01` to its end) is flashed at its middle.
            let xy = |p: &str| -> (i64, i64) { let (x, y) = p.split_once('Y').unwrap(); (mm(&x[1..]), mm(y)) };
            let at = if let Some(r) = line.strip_prefix("G00") {
                start = Some(xy(r));
                continue;
            } else if let Some(r) = line.strip_prefix("G01") {
                let (a, b) = (start.take().expect("G01 without G00"), xy(r));
                ((a.0 + b.0) / 2, (a.1 + b.1) / 2)
            } else {
                xy(line)
            };
            for (side, pads) in [("top", &top), ("bottom", &bottom)] {
                assert!(pads.iter().any(|p| (p.0 - at.0).abs() <= 5_000 && (p.1 - at.1).abs() <= 5_000), "plated hole {line} has no pad on the {side}");
            }
            hits += 1;
        }
        assert!(hits >= 16, "only {hits} plated holes");
    }

    #[test]
    fn a_connector_courtyard_on_either_courtyard_layer_reaches_the_edge() {
        use coppercraft_model::geom::{BoardPlacement, mm, pt};
        use coppercraft_model::pcb::{Board, Component, Edge, Item, Kind, Layer};
        let c = [pt(0, 0), pt(mm(30.0), 0), pt(mm(30.0), mm(30.0)), pt(0, mm(30.0))];
        let outline: Vec<Edge> = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        for layer in [Layer::COURTYARD, Layer::BOTTOM_COURTYARD] {
            // The body reaches the left edge; the part's own centre is 5 mm in.
            let mut fp = coppercraft_parts::builtin()[0].footprint.clone();
            fp.name = "USB_C".into();
            let q = [pt(mm(-5.0), mm(-2.0)), pt(mm(2.0), mm(-2.0)), pt(mm(2.0), mm(2.0)), pt(mm(-5.0), mm(2.0))];
            // A pad well inboard, so ignoring the courtyard would report the part.
            let mut pad = fp.items.iter().find(|i| matches!(i.kind, Kind::Pad(_))).unwrap().clone();
            if let Kind::Pad(p) = &mut pad.kind {
                p.at = pt(0, 0);
            }
            fp.items = (0..4).map(|i| Item { id: coppercraft_model::Id(i as u64 + 1), origin: None, net: None, kind: Kind::Track { layer, a: q[i], b: q[(i + 1) % 4], width: 50_000 } }).chain([pad]).collect();
            let comp = Component { part: Default::default(), id: coppercraft_model::Id(9), origin: None, designator: "J1".into(), placement: BoardPlacement { at: pt(mm(5.0), mm(15.0)), rotation: 0.0, mirror: false }, footprint: fp, params: vec![], unique_id: String::new(), locked: false };
            let mut b = Board { outline: outline.clone(), components: vec![comp.into()], ..Default::default() };
            assert_eq!(super::edge_connectors(&b), Vec::<serde_json::Value>::new(), "{layer:?}");
            // Moved in, it is still reported.
            let mut far = (*b.components[0]).clone();
            far.placement.at = pt(mm(15.0), mm(15.0));
            b.components[0] = far.into();
            assert_eq!(super::edge_connectors(&b).len(), 1, "{layer:?}");
        }
    }

    #[test]
    fn a_usb_c_with_its_edge_mark_on_the_outline_is_at_the_edge() {
        let mut s = crate::session();
        for (id, p) in [("pcb.board.add", json!({"name": "T"})), ("pcb.outline.polygon", json!({"board": 0, "points": [[0, 0], ["30mm", 0], ["30mm", "30mm"], [0, "30mm"]]})), ("pcb.place.footprint", json!({"board": 0, "part": "USB-C-16P", "designator": "J1", "at": ["15mm", "3.185mm"]}))] {
            s.run(id, p).unwrap();
        }
        let b = &mut s.project.boards[0];
        let mut j = (*b.components[0]).clone();
        let marks: Vec<_> = j.footprint.items.iter().filter_map(|i| match i.kind { coppercraft_model::pcb::Kind::Track { layer: coppercraft_model::pcb::Layer::BOARD_EDGE, a, b, .. } => Some([j.placement.apply(a).y, j.placement.apply(b).y]), _ => None }).collect();
        assert_eq!(marks, [[0, 0]], "the mark lies on the outline");
        assert_eq!(super::edge_connectors(b), Vec::<serde_json::Value>::new());
        j.placement.at.y = coppercraft_model::geom::mm(5.5);
        b.components[0] = j.into();
        assert_eq!(super::edge_connectors(b).len(), 1);
    }

    #[test]
    fn every_builtin_footprint_alone_passes_drc() {
        use coppercraft_model::geom::{mm, pt};
        use coppercraft_model::geom::BoardPlacement;
        use coppercraft_model::pcb::{Board, Component, Edge};
        // Room for a 40-pin header, which is 100 mm long from its first pin.
        let c = [pt(0, 0), pt(mm(240.0), 0), pt(mm(240.0), mm(240.0)), pt(0, mm(240.0))];
        let outline: Vec<Edge> = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        let mut bad = vec![];
        for part in coppercraft_parts::builtin() {
            let comp = Component { part: Default::default(), id: coppercraft_model::Id(1), origin: None, designator: "U1".into(), placement: BoardPlacement { at: pt(mm(120.0), mm(120.0)), rotation: 0.0, mirror: false }, footprint: part.footprint.clone(), params: vec![], unique_id: String::new(), locked: false };
            let b = Board { outline: outline.clone(), components: vec![comp.into()], rules: coppercraft_model::rules::RuleSet::starter().rules, ..Default::default() };
            for v in coppercraft_drc::check_rules(&b, &b.rules) {
                bad.push(format!("{}: {:?} {}", part.id, v.kind, v.message));
            }
        }
        assert!(bad.is_empty(), "{} violations:\n{}", bad.len(), bad.join("\n"));
    }

    fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = vec![];
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
        }
        out
    }
}
