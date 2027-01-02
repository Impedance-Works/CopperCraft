//! Object properties and sets of objects, as Altium's Properties panel, Find Similar Objects and
//! the Bill of Materials / pick-and-place reports.

use super::board::{LayerArg, layer};
use super::net::{net_named, take_teardrops};
use super::{Len, P, Targets, board_mut, targets};
use crate::{Command, Error, Sel, Session, params};
use coppercraft_model::{Id, param, pcb, sch};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_ITEMS_SET, &EDIT_FIND_SIMILAR, &REPORTS_BOM, &REPORTS_PICK_PLACE]
}

cmd!(PCB_ITEMS_SET, "pcb.items.set", "Set Object Properties", "Change free board objects (`items`, or the selection), as the Properties panel does. Tracks: `start`, `end`, `width`, `layer`. Arcs: `centre`, `radius`, `start_angle`, `end_angle` (degrees counter-clockwise), `width`, `layer`. Vias: `at`, `diameter`, `hole`, `from` and `to` (copper layers). Free pads: `at`, `angle`, `name`, `size` [x, y], `shape` (round, rect, octagon, roundrect), `layer` (pads without a hole), `hole` and `plated` (pads with one); `size` and `shape` set the top of a pad whose bottom is different, and `warnings` says so. Any copper kind: `net` (a name, or null for no net; text and dimensions have none). Vias and free pads also take `mask` (covered, open_top, open_bottom or open) and `mask_expansion` (a length, or null for the board rules). Vias also take `protection`, how the fab closes them up: an IPC-4761 type such as VII (filled and capped), or null for none. Tracks, arcs, vias, fills and pours also take `locked` (true or false). Only the fields you give change; each one must apply to at least one item. Component pads come from the footprint: use pcb.component.set to change it.", edits: true,
    example: json!({"items": [{"in": "board", "board": 0, "id": 40}], "width": "0.4mm", "layer": "bottom"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            #[serde(flatten)] t: Targets,
            width: Option<Len>, layer: Option<LayerArg>, diameter: Option<Len>, hole: Option<Len>, size: Option<[Len; 2]>,
            start: Option<P>, end: Option<P>, centre: Option<P>, radius: Option<Len>, start_angle: Option<f64>, end_angle: Option<f64>,
            at: Option<P>, from: Option<LayerArg>, to: Option<LayerArg>, angle: Option<f64>, name: Option<String>, shape: Option<super::board_edit::Shape>, plated: Option<bool>,
            mask: Option<String>, #[serde(default, deserialize_with = "some")] mask_expansion: Option<Option<Len>>,
            #[serde(default, deserialize_with = "some")] protection: Option<Option<String>>,
            #[serde(default, deserialize_with = "some")] net: Option<Option<String>>, locked: Option<bool>,
        }
        let a: A = params("pcb.items.set", v)?;
        let mask = a.mask.as_deref().map(mask_open).transpose()?;
        let protection = a.protection.as_ref().map(|p| match p.as_deref() {
            None => Ok(None),
            Some(w) => pcb::ViaProtection::parse(w).map(Some).ok_or_else(|| Error::Refused(format!("protection must be an IPC-4761 type: Ia, Ib, IIa, IIb, IIIa, IIIb, IVa, IVb, V, VIa, VIb or VII (or null for none), not \"{w}\""))),
        }).transpose()?;
        let items = targets(s, a.t)?;
        // Each field given, and whether it found an item it applies to.
        let mut given: Vec<(&str, &str, bool)> = [
            (a.width.is_some(), "width", "tracks and arcs"), (a.layer.is_some(), "layer", "tracks, arcs and pads without a hole"), (a.diameter.is_some(), "diameter", "vias"),
            (a.hole.is_some(), "hole", "vias and pads with a hole"), (a.size.is_some(), "size", "free pads"), (a.start.is_some(), "start", "tracks"), (a.end.is_some(), "end", "tracks"),
            (a.centre.is_some(), "centre", "arcs"), (a.radius.is_some(), "radius", "arcs"), (a.start_angle.is_some(), "start_angle", "arcs"), (a.end_angle.is_some(), "end_angle", "arcs"),
            (a.at.is_some(), "at", "vias and pads"), (a.from.is_some(), "from", "vias"), (a.to.is_some(), "to", "vias"), (a.angle.is_some(), "angle", "pads"),
            (a.name.is_some(), "name", "pads"), (a.shape.is_some(), "shape", "pads"), (a.plated.is_some(), "plated", "pads with a hole"), (a.net.is_some(), "net", "any copper"),
            (a.mask.is_some(), "mask", "vias and pads"), (a.mask_expansion.is_some(), "mask_expansion", "vias and pads"), (a.protection.is_some(), "protection", "vias"),
            (a.locked.is_some(), "locked", "tracks, arcs, vias, fills and pours"),
        ].into_iter().filter(|g| g.0).map(|(_, k, w)| (k, w, false)).collect();
        if given.is_empty() {
            return Err(Error::Refused("give at least one property to change, such as width, layer, net, at, start or size".into()));
        }
        for (name, l) in [("width", &a.width), ("diameter", &a.diameter), ("hole", &a.hole), ("radius", &a.radius)] {
            if l.as_ref().is_some_and(|l| l.0 <= 0) {
                return Err(Error::Refused(format!("{name} must be more than 0")));
            }
        }
        if a.size.as_ref().is_some_and(|[x, y]| x.0 <= 0 || y.0 <= 0) {
            return Err(Error::Refused("a pad size must be more than 0 both ways".into()));
        }
        let mut hit = |k: &str| given.iter_mut().filter(|g| g.0 == k).for_each(|g| g.2 = true);
        let mut changed = 0;
        let mut warnings = vec![];
        if let Some(net) = &a.net {
            take_teardrops(s, &items, net.as_deref())?;
        }
        // Where each item is, so a large selection does not search the board once an item.
        let mut at: std::collections::HashMap<usize, std::collections::HashMap<Id, usize>> = Default::default();
        let mut held: std::collections::HashMap<usize, std::collections::HashSet<Id>> = Default::default();
        let mut lock: std::collections::HashMap<usize, Vec<Id>> = Default::default();
        for sel in items {
            if let Sel::Part { board, id, item } = sel {
                let (c, i) = super::part_item(s, board, id, item)?;
                return Err(super::owned(c, &i.kind));
            }
            let Sel::Board { board, id } = sel else { return Err(Error::Refused("pcb.items.set works on board items; for schematic items use sch.set_property".into())) };
            let b = board_mut(s, board)?;
            let moving = a.start.is_some() || a.end.is_some() || a.centre.is_some() || a.radius.is_some() || a.start_angle.is_some() || a.end_angle.is_some() || a.at.is_some();
            if moving && a.locked != Some(false) && held.entry(board).or_insert_with(|| b.locked_ids()).contains(&Id(id)) {
                return Err(super::locked_item_error(b, Id(id)));
            }
            let last = b.stack.copper_count().max(2) as u8 - 1;
            let l = a.layer.as_ref().map(|l| layer(b, l)).transpose()?;
            let (from, to) = (a.from.as_ref().map(|l| layer(b, l)).transpose()?, a.to.as_ref().map(|l| layer(b, l)).transpose()?);
            let net = a.net.as_ref().map(|n| n.as_deref().map(|name| net_named(b, name)));
            let at = at.entry(board).or_insert_with(|| b.items.iter().enumerate().map(|(k, i)| (i.id, k)).collect());
            let Some(item) = at.get(&Id(id)).map(|k| &mut b.items[*k]) else {
                let what = if b.components.iter().any(|c| c.id == Id(id)) { "is a component (use pcb.component.set)" } else { "is not on the board" };
                return Err(Error::Refused(format!("item {id} {what}")));
            };
            let item_id = item.id;
            let mut is_lockable = false;
            match &mut item.kind {
                pcb::Kind::Track { layer: il, width: w, a: p, b: q } => {
                    is_lockable = true;
                    if let Some(x) = &a.width { (*w, _) = (x.0, hit("width")); }
                    if let Some(x) = l { (*il, _) = (x, hit("layer")); }
                    if let Some(x) = a.start { (*p, _) = (x.pt(), hit("start")); }
                    if let Some(x) = a.end { (*q, _) = (x.pt(), hit("end")); }
                    if p == q {
                        return Err(Error::Refused(format!("track {id} would have no length: give `start` and `end` different points")));
                    }
                }
                pcb::Kind::Arc { layer: il, width: w, arc } => {
                    is_lockable = true;
                    if let Some(x) = &a.width { (*w, _) = (x.0, hit("width")); }
                    if let Some(x) = l { (*il, _) = (x, hit("layer")); }
                    if let Some(x) = a.centre { (arc.centre, _) = (x.pt(), hit("centre")); }
                    if let Some(x) = &a.radius { (arc.radius, _) = (x.0, hit("radius")); }
                    if a.start_angle.is_some() || a.end_angle.is_some() {
                        let start = a.start_angle.unwrap_or(arc.start).rem_euclid(360.0);
                        let end = a.end_angle.unwrap_or(arc.start + arc.sweep).rem_euclid(360.0);
                        *arc = coppercraft_model::geom::Arc::from_angles(arc.centre, arc.radius, start, end);
                        hit("start_angle");
                        hit("end_angle");
                    }
                }
                pcb::Kind::Via(v) => {
                    is_lockable = true;
                    let (d, h) = (a.diameter.as_ref().map_or(v.diameter, |x| x.0), a.hole.as_ref().map_or(v.hole, |x| x.0));
                    if h >= d {
                        return Err(Error::Refused(format!("via {id}: the hole ({:.3} mm) must be smaller than the diameter ({:.3} mm)", h as f64 / 1e6, d as f64 / 1e6)));
                    }
                    (v.diameter, v.hole) = (d, h);
                    if a.diameter.is_some() { hit("diameter"); }
                    if a.hole.is_some() { hit("hole"); }
                    if let Some(x) = a.at { (v.at, _) = (x.pt(), hit("at")); }
                    for (want, end, key) in [(from, &mut v.from, "from"), (to, &mut v.to, "to")] {
                        if let Some(x) = want {
                            if !matches!(x, pcb::Layer::Copper(_)) {
                                return Err(Error::Refused(format!("a via starts and ends on copper layers, not {x:?}: use top, bottom or a copper number")));
                            }
                            (*end, _) = (x, hit(key));
                        }
                    }
                    if v.from == v.to {
                        return Err(Error::Refused(format!("via {id} would start and end on the same layer: pick two different copper layers")));
                    }
                    if let Some(m) = mask { (v.mask.open, _) = (m, hit("mask")); }
                    match protection {
                        Some(Some(p)) => {
                            v.mask.protection = Some(p);
                            v.mask.open = p.openings(v.mask.open);
                            hit("protection");
                        }
                        Some(None) => {
                            v.mask.protection = None;
                            hit("protection");
                        }
                        None if a.mask.is_some() => {
                            if let Some(p) = v.mask.protection {
                                let want = p.openings(v.mask.open);
                                if want != v.mask.open {
                                    v.mask.protection = None;
                                    let need = if want.top { "open on top" } else if want.bottom { "closed on top and open on bottom" } else { "closed on both sides" };
                                    warnings.push(format!("via {id}: type {} needs the mask {need}, so its protection was taken off", p.code()));
                                }
                            }
                        }
                        None => {}
                    }
                    if let Some(e) = a.mask_expansion { (v.mask.expansion, _) = (e.map(|l| l.0), hit("mask_expansion")); }
                }
                pcb::Kind::Pad(p) => {
                    if let Some([x, y]) = &a.size { (p.size, _) = (coppercraft_model::geom::Point { x: x.0, y: y.0 }, hit("size")); }
                    if let Some(x) = a.at { (p.at, _) = (x.pt(), hit("at")); }
                    if let Some(x) = a.angle { (p.angle, _) = (x.rem_euclid(360.0), hit("angle")); }
                    if let Some(x) = &a.name { (p.name, _) = (x.trim().to_string(), hit("name")); }
                    if let Some(x) = a.shape { (p.shape, _) = (x.pad(), hit("shape")); }
                    let own = [("inner layer", p.mid), ("bottom", p.bottom)].into_iter().filter_map(|(what, s)| Some((what, s.filter(|s| *s != (p.shape, p.size))?)));
                    for (what, (shape, z)) in own.filter(|_| a.size.is_some() || a.shape.is_some()) {
                        warnings.push(format!("pad {id} ({}) has its own {what} shape, still {shape:?} {:.3} x {:.3} mm: only its top changed (for the same shape on every layer, delete it and place it again with pcb.place.pad)", p.name, z.x as f64 / 1e6, z.y as f64 / 1e6));
                    }
                    match &mut p.hole {
                        Some(h) => {
                            if let Some(x) = &a.hole { (h.diameter, _) = (x.0, hit("hole")); }
                            if let Some(x) = a.plated { (h.plated, _) = (x, hit("plated")); }
                        }
                        None => {
                            if let Some(x) = l {
                                if !x.is_copper() || x == pcb::Layer::MultiLayer {
                                    return Err(Error::Refused(format!("pad {id} goes on one copper layer, not {x:?}: use top, bottom or a copper number")));
                                }
                                (p.layer, _) = (x, hit("layer"));
                            }
                        }
                    }
                    if let Some(h) = &p.hole && h.diameter >= p.size.x.min(p.size.y) {
                        return Err(Error::Refused(format!("pad {id}: the hole ({:.3} mm) must be smaller than the pad ({:.3} mm)", h.diameter as f64 / 1e6, p.size.x.min(p.size.y) as f64 / 1e6)));
                    }
                    if let Some(m) = mask {
                        if p.hole.is_some() {
                            (p.expansion.tented, _) = (pcb::Sides { top: !m.top, bottom: !m.bottom }, hit("mask"));
                        } else {
                            let top = p.layer == pcb::Layer::Copper(0);
                            let bottom = p.layer == pcb::Layer::Copper(last);
                            // Its own side decides: open on the other side only leaves it covered.
                            if top { p.expansion.tented.top = !m.top; }
                            if bottom { p.expansion.tented.bottom = !m.bottom; }
                            if top || bottom { hit("mask"); }
                        }
                    }
                    if let Some(e) = a.mask_expansion { (p.expansion.mask, _) = (e.map(|l| l.0), hit("mask_expansion")); }
                    if let Some(n) = net {
                        p.net = n;
                    }
                }
                pcb::Kind::Pour(p) => {
                    is_lockable = true;
                    if let Some(n) = net {
                        p.net = n;
                    }
                }
                pcb::Kind::Fill { .. } => is_lockable = true,
                pcb::Kind::Text(_) if net.is_some() => {
                    return Err(Error::Refused(format!("item {id} is text, which has no net: remove it from the items, or set a property other than net")));
                }
                pcb::Kind::Dimension(_) if net.is_some() => {
                    return Err(Error::Refused(format!("item {id} is a dimension, which has no net: remove it from the items, or set a property other than net")));
                }
                _ => {}
            }
            if let Some(n) = net {
                item.net = n;
                hit("net");
            }
            if a.locked.is_some() {
                if !is_lockable {
                    return Err(Error::Refused(format!("item {id} is not a track, arc, via, fill or pour, so it cannot be locked")));
                }
                lock.entry(board).or_default().push(item_id);
                hit("locked");
            }
            changed += 1;
        }
        for (board, ids) in lock {
            board_mut(s, board)?.set_locked_all(&ids, a.locked == Some(true));
        }
        if let Some((k, what, _)) = given.iter().find(|g| !g.2) {
            return Err(Error::Refused(format!("none of the items takes `{k}` (it is for {what}): select those first")));
        }
        let mut out = json!({"changed": changed});
        if !warnings.is_empty() {
            out["warnings"] = json!(warnings);
        }
        Ok(out)
    });

/// The sides a mask setting leaves open: "covered", "open_top", "open_bottom" or "open".
fn mask_open(w: &str) -> crate::Result<pcb::Sides> {
    Ok(match w {
        "covered" => pcb::Sides { top: false, bottom: false },
        "open_top" => pcb::Sides { top: true, bottom: false },
        "open_bottom" => pcb::Sides { top: false, bottom: true },
        "open" => pcb::Sides { top: true, bottom: true },
        x => return Err(Error::Refused(format!("mask `{x}` is not a setting for a via or pad: use \"covered\", \"open_top\", \"open_bottom\" or \"open\""))),
    })
}

/// A field can be given, or null to go back to the board rules; a missing field is unchanged.
fn some<'de, D, T>(d: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

cmd!(EDIT_FIND_SIMILAR, "edit.find_similar", "Find Similar Objects", "Find the objects on the same sheet or board that match `item` (or the one selected object) in every property named in `same`, and differ on properties named in `different` (kind, net, layer, width, diameter, hole, size, footprint, value, comment, side, lib_ref, text; on a schematic also description, rotation, style, io, font, text_size). `sheets` ([0, 2]) looks on those schematic sheets too (every sheet index for all of them). Returns the reference object's `props`, the matching `items` and `expression` (the same test as an SCH or PCB Filter query), and selects the matches unless `select` is false (`add: true` keeps the current selection too). Then apply one edit to the whole set, e.g. pcb.items.set with the returned items.", edits: false, effect: Selects,
    example: json!({"same": ["kind", "net", "width"], "select": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { item: Option<Sel>, #[serde(default = "kind_only")] same: Vec<String>, #[serde(default)] different: Vec<String>, #[serde(default = "yes")] select: bool, sheets: Option<Vec<usize>>, #[serde(default)] add: bool }
        let a: A = params("edit.find_similar", v)?;
        let item = match (a.item, s.selection.as_slice()) {
            (Some(i), _) => i,
            (None, [one]) => *one,
            (None, []) => return Err(Error::Refused("select one object first, or give `item`".into())),
            (None, many) => return Err(Error::Refused(format!("{} objects are selected: select one, or give `item`", many.len()))),
        };
        let all = objects(s, item, a.sheets);
        let Some(props) = all.iter().find(|(sel, _)| *sel == item).map(|(_, p)| p.clone()) else { return Err(Error::Refused(format!("{item:?} is not in the design"))) };
        for k in a.same.iter().chain(&a.different) {
            if !props.contains_key(k.as_str()) {
                let has: Vec<&String> = props.keys().collect();
                return Err(Error::Refused(format!("this object has no `{k}`; it has {has:?}")));
            }
        }
        let items: Vec<Sel> = all.into_iter().filter(|(_, p)| {
            a.same.iter().all(|k| p.get(k) == props.get(k)) &&
                a.different.iter().all(|k| p.get(k).is_some_and(|value| Some(value) != props.get(k)))
        }).map(|(sel, _)| sel).collect();
        if a.select {
            if !a.add {
                s.selection.clear();
            }
            for i in &items {
                if !s.selection.contains(i) {
                    s.selection.push(*i);
                }
            }
        }
        let expression = expression(&props, &a.same, &a.different, matches!(item, Sel::Sheet { .. }));
        Ok(json!({"props": props, "count": items.len(), "items": items, "expression": expression}))
    });

/// Find Similar's Create Expression: the `same` and `different` tests the filter query language
/// can state, such as `ObjectKind = 'Net Label' and Name = 'SDA'`. Sizes, fonts and angles have no
/// query property and are left out.
fn expression(props: &Map<String, Value>, same: &[String], different: &[String], sheet: bool) -> String {
    let field = |k: &str| match k {
        "kind" => Some("ObjectKind"),
        "net" => Some("Net"),
        "layer" => Some("Layer"),
        "footprint" => Some("Footprint"),
        "comment" => Some("Comment"),
        "value" => Some("Value"),
        "lib_ref" => Some("LibRef"),
        "description" => Some("Description"),
        "text" if sheet => Some("Name"),
        _ => None,
    };
    let tests = same.iter().map(|k| (k, "=")).chain(different.iter().map(|k| (k, "<>")));
    let parts: Vec<String> = tests
        .filter_map(|(k, op)| Some(format!("{} {op} '{}'", field(k)?, props.get(k)?.as_str()?)))
        .collect();
    if parts.is_empty() { "All".into() } else { parts.join(" and ") }
}

fn kind_only() -> Vec<String> {
    vec!["kind".into()]
}

fn yes() -> bool {
    true
}

/// Every object in the same document as `item`, with the properties Find Similar compares.
fn objects(s: &Session, item: Sel, sheets: Option<Vec<usize>>) -> Vec<(Sel, Map<String, Value>)> {
    let mut out = vec![];
    match item {
        Sel::Board { board, .. } | Sel::Part { board, .. } => {
            let Some(b) = s.project.boards.get(board) else { return out };
            let last = b.stack.copper_count().max(2) as u8 - 1;
            let flip = b.flip();
            for c in &b.components {
                let mut m = Map::new();
                m.insert("kind".into(), json!("Component"));
                m.insert("footprint".into(), json!(c.footprint.name));
                m.insert("comment".into(), json!(param(&c.params, "Comment").or_else(|| param(&c.params, "Value")).unwrap_or("")));
                m.insert("side".into(), json!(if c.bottom() { "Bottom" } else { "Top" }));
                out.push((Sel::Board { board, id: c.id.0 }, m));
                let pl = c.placement.xf();
                for i in &c.footprint.items {
                    let k = super::convert::placed(&i.kind, &pl, flip, &c.designator);
                    out.push((Sel::Part { board, id: c.id.0, item: i.id.0 }, item_props(i.net, &k, last, b)));
                }
            }
            for i in &b.items {
                out.push((Sel::Board { board, id: i.id.0 }, item_props(i.net, &i.kind, last, b)));
            }
        }
        Sel::Sheet { sheet: at, .. } => {
            // The reference object's own sheet is always in scope.
            let mut sheets = sheets.unwrap_or_default();
            if !sheets.contains(&at) {
                sheets.insert(0, at);
            }
            for sheet in sheets {
                let Some(sh) = s.project.sheets.get(sheet) else { continue };
                for i in &sh.items {
                    let mut m = Map::new();
                    let font = |f: &pcb::TextFont| f.label("Default");
                    let turn = |a: f64| json!(a.rem_euclid(360.0));
                    match &i.kind {
                        sch::Kind::NetLabel(l) => {
                            m.insert("font".into(), json!(font(&l.font)));
                            m.insert("rotation".into(), turn(l.angle));
                        }
                        sch::Kind::Text(t) => {
                            m.insert("font".into(), json!(font(&t.font)));
                            m.insert("text_size".into(), json!(t.size));
                            m.insert("rotation".into(), turn(t.angle));
                        }
                        sch::Kind::TextFrame(t) => {
                            m.insert("font".into(), json!(font(&t.font)));
                            m.insert("text_size".into(), json!(t.size));
                        }
                        sch::Kind::Component(c) => {
                            m.insert("description".into(), json!(c.description));
                            m.insert("rotation".into(), turn(c.placement.rotation));
                        }
                        sch::Kind::PowerPort(p) => {
                            m.insert("style".into(), json!(p.style));
                            m.insert("rotation".into(), turn(p.angle));
                        }
                        sch::Kind::Port(p) => {
                            m.insert("io".into(), json!(p.io));
                        }
                        _ => {}
                    }
                    match &i.kind {
                        sch::Kind::Component(c) => {
                            m.insert("lib_ref".into(), json!(c.lib_ref));
                            m.insert("value".into(), json!(param(&c.params, "Value").unwrap_or("")));
                            m.insert("footprint".into(), json!(c.footprints.first().cloned().unwrap_or_default()));
                        }
                        sch::Kind::NetLabel(sch::Label { text, .. }) | sch::Kind::PowerPort(sch::PowerPort { net: text, .. }) | sch::Kind::Port(sch::Port { name: text, .. }) | sch::Kind::Text(sch::Text { text, .. }) | sch::Kind::TextFrame(sch::TextFrame { text, .. }) => {
                            m.insert("text".into(), json!(text));
                        }
                        sch::Kind::HarnessConnector(sch::HarnessConnector { type_name: text, .. }) | sch::Kind::SignalHarness { name: text, .. } | sch::Kind::ParameterSet(sch::ParameterSet { name: text, .. }) | sch::Kind::Blanket(sch::Blanket { name: text, .. }) => {
                            m.insert("text".into(), json!(text));
                        }
                        _ => {}
                    }
                    let kind = i.kind.title();
                    m.insert("kind".into(), json!(kind));
                    out.push((Sel::Sheet { sheet, id: i.id.0 }, m));
                }
            }
        }
    }
    out
}

/// The properties Find Similar compares for one board item, `kind` as it lies on the board.
fn item_props(net: Option<pcb::NetId>, kind: &pcb::Kind, last: u8, b: &pcb::Board) -> Map<String, Value> {
    let mut m = Map::new();
    let mut put = |k: &str, v: Value| {
        m.insert(k.into(), v);
    };
    let kind_name = match kind {
        pcb::Kind::Track { layer, width, .. } => {
            put("layer", json!(layer_text(*layer, last)));
            put("width", json!(width));
            "Track"
        }
        pcb::Kind::Arc { layer, width, .. } => {
            put("layer", json!(layer_text(*layer, last)));
            put("width", json!(width));
            "Arc"
        }
        pcb::Kind::Via(v) => {
            put("diameter", json!(v.diameter));
            put("hole", json!(v.hole));
            "Via"
        }
        pcb::Kind::Pad(p) => {
            put("layer", json!(layer_text(p.layer, last)));
            put("size", json!([p.size.x, p.size.y]));
            put("hole", json!(p.hole.as_ref().map(|h| h.diameter)));
            "Pad"
        }
        pcb::Kind::Fill { layer, .. } | pcb::Kind::Region { layer, .. } => {
            put("layer", json!(layer_text(*layer, last)));
            if matches!(kind, pcb::Kind::Fill { .. }) { "Fill" } else { "Region" }
        }
        pcb::Kind::Text(t) => {
            put("text", json!(t.text));
            "Text"
        }
        pcb::Kind::Pour(p) => {
            put("layer", json!(layer_text(p.layer, last)));
            "Polygon"
        }
        pcb::Kind::Dimension(d) => {
            put("layer", json!(layer_text(d.layer, last)));
            put("text", json!(d.label()));
            "Dimension"
        }
    };
    put("kind", json!(kind_name));
    if !matches!(kind, pcb::Kind::Text(_)) {
        let n = match kind {
            pcb::Kind::Pad(p) => p.net.or(net),
            pcb::Kind::Pour(p) => p.net.or(net),
            _ => net,
        };
        let name = n.and_then(|n| b.net_name(n)).unwrap_or("No Net");
        put("net", json!(name));
    }
    m
}

/// A layer as the app names it.
fn layer_text(l: pcb::Layer, last: u8) -> String {
    match l {
        pcb::Layer::Copper(0) => "Top Layer".into(),
        pcb::Layer::Copper(n) if n == last => "Bottom Layer".into(),
        pcb::Layer::Copper(n) => format!("Mid-Layer {n}"),
        pcb::Layer::TopOverlay | pcb::Layer::BottomOverlay => l.word(),
        other => {
            let d = format!("{other:?}");
            let mut out = String::new();
            for (i, c) in d.chars().enumerate() {
                if i > 0 && c.is_ascii_uppercase() {
                    out.push(' ');
                }
                out.push(c);
            }
            out.replace('(', " ").replace(')', "")
        }
    }
}

/// The variant an output builds: the one named, else the active one; "" is the base design.
pub(super) fn variant_or_active(p: &coppercraft_model::Project, named: Option<String>) -> Option<String> {
    named.or_else(|| p.active_variant().map(|v| v.name.clone())).filter(|v| !v.is_empty())
}

/// The variant a report is for, the design with a panel's copies placed, and the board's bill;
/// refused with `export_anyway: false` when the bill has errors.
fn bill(s: &Session, board: usize, variant: Option<String>, anyway: Option<bool>) -> crate::Result<(Option<String>, coppercraft_model::Project, coppercraft_outjob::Rows)> {
    let variant = variant_or_active(&s.project, variant);
    let project = coppercraft_model::panel::flatten_project(&s.project, board).map_err(Error::Refused)?;
    let b = project.boards.get(board).ok_or_else(|| Error::Refused(format!("there is no board {board} (add one with pcb.board.add)")))?;
    let bill = super::bom_checks::rows(s, &project, Some(b), variant.as_deref())?;
    super::bom_checks::stop(&bill.findings, anyway != Some(false))?;
    Ok((variant, project, bill))
}

/// What each row of the bill is, with the problems its parts have.
fn bill_lines(lines: &[coppercraft_outjob::BillLine], problems: &[coppercraft_outjob::Finding], columns: &[String]) -> Vec<Value> {
    let mut of: std::collections::HashMap<&str, Vec<&coppercraft_outjob::Finding>> = Default::default();
    for (p, d) in problems.iter().flat_map(|p| p.parts.iter().map(move |d| (p, d))) {
        of.entry(d).or_default().push(p);
    }
    lines.iter().map(|l| {
        let mut found: Vec<&coppercraft_outjob::Finding> = vec![];
        for p in l.parts.iter().filter_map(|d| of.get(d.as_str())).flatten().filter(|_| l.fitted) {
            if !found.iter().any(|f| std::ptr::eq(*f, *p)) {
                found.push(p);
            }
        }
        let status = if !l.fitted { "not_fitted" } else if found.iter().any(|f| f.is_error()) { "error" } else if found.is_empty() { "ok" } else { "warning" };
        json!({"number": l.number, "parts": l.parts, "fitted": l.fitted, "status": status, "problems": found.iter().map(|f| f.kind).collect::<Vec<_>>(), "changed": l.changed.iter().map(|c| &columns[*c]).collect::<Vec<_>>()})
    }).collect()
}

cmd!(REPORTS_BOM, "reports.bill_of_materials", "Bill of Materials", "The bill of materials of board `board` as a table: `columns` and `rows` (grouped by `group_by`, default Comment, Footprint and MPN, unless `group` is false), for `variant` (default the active variant; \"\" for the base design) with its `not_fitted` parts (left off by the variant or a DNP parameter) listed apart, with `warnings` such as parts that have no MPN, `problems` and `available` (every column name you can ask for: the standard ones, then each parameter name the parts carry). `columns` picks and orders the columns; `sort` orders the rows (column names, each optionally followed by asc or desc, such as Quantity desc; default by designator); `include_not_fitted` also lists the parts left off, marked in a Fitted column; the default set is Designator, Comment, Description, Footprint, Quantity, Manufacturer, MPN, Supplier, Supplier PN. A part whose DNP parameter is yes, or that the variant does not fit, is left out, and so is one the variant marks not in the bill of materials (`project.variant.set_flags`). A parameter value of `*` counts as empty, as Altium writes it. What each part is comes from the schematic, even when the board is behind it. A Mechanical part that is not on the board is still a line, from its schematic parameters. `problems` lists what does not agree, each with its `kind`, `severity`, `parts`, `details` and `fix`: a part deleted from the schematic that this BOM lists (not_in_schematic), a value that is not the part number's (value_part_number) or an alternate with another footprint (alternate_footprint) is an error, counted in `errors`, and stops an export until it is fixed or asked for with `export_anyway: true`; a board that is behind (board_differs) or has a field of its own (only_on_board), a part with no part number (no_part_number) or no supplier's (no_supplier_number) and a line of several part numbers (several_part_numbers) are warnings. `lines` says of each row its `number` in the whole bill (the lines left off counted too), its `parts`, whether it is `fitted`, its `status` (ok, warning, error or not_fitted), the kinds of `problems` it has and the columns the variant `changed`. `export_anyway: false` refuses here too when there are errors. outjob.run, reports.export_xlsx, reports.export_csv and export.pdf.bom write the same table to a file (xlsx, csv, pdf, tsv or html).", edits: false, effect: Reads,
    example: json!({"board": 0, "group": true, "group_by": ["Comment", "Footprint", "MPN"], "columns": ["Designator", "Comment", "Description", "Footprint", "Quantity", "Manufacturer", "MPN", "Supplier", "Supplier PN"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, variant: Option<String>, #[serde(default = "yes")] group: bool, columns: Option<Vec<String>>, group_by: Option<Vec<String>>, #[serde(default)] sort: Vec<String>, #[serde(default)] include_not_fitted: bool, export_anyway: Option<bool> }
        let a: A = params("reports.bill_of_materials", v)?;
        let (variant, project, bill) = bill(s, a.board, a.variant, a.export_anyway)?;
        let b = &project.boards[a.board];
        let mut set = coppercraft_outjob::BomSettings { group: a.group, sort: a.sort, include_not_fitted: a.include_not_fitted, ..Default::default() };
        if let Some(c) = a.columns {
            set.columns = c;
        }
        if let Some(g) = a.group_by.filter(|g| !g.is_empty()) {
            set.group_by = g;
        }
        let mut warnings = vec![];
        let table = bill.bill(&set, &mut warnings);
        let (columns, rows) = table.table;
        let mut problems = bill.findings.clone();
        problems.extend(table.findings);
        let lines = bill_lines(&table.lines, &problems, &columns);
        let mut available: Vec<String> = ["Designator", "Comment", "Description", "Footprint", "Quantity", "Manufacturer", "MPN", "Supplier", "Supplier PN", "LCSC Part #", "Verified", "Item #"].map(String::from).to_vec();
        for p in b.components.iter().flat_map(|c| c.params.iter()).chain(project.sch_components().flat_map(|(_, k)| k.params.iter())) {
            if !available.iter().any(|x| x.eq_ignore_ascii_case(&p.name)) && !p.name.is_empty() && !p.name.starts_with('_') {
                available.push(p.name.clone());
            }
        }
        let errors = problems.iter().filter(|f| f.is_error()).count();
        Ok(json!({"columns": columns, "rows": rows, "lines": lines, "warnings": warnings, "problems": problems, "errors": errors, "variant": variant, "not_fitted": bill.not_fitted(), "available": available}))
    });

cmd!(REPORTS_PICK_PLACE, "reports.pick_place", "Pick and Place", "The pick-and-place (centroid) table of board `board`: each fitted component's designator, value, package, centre X and Y in `units` (mm or mil; the middle of the part's pad centres, as Altium writes it), rotation and side, as `columns` and `rows`, for `variant` (default the active variant; \"\" for the base design), leaving out parts the variant does not fit or marks not in the position files (`project.variant.set_flags`), with the same `problems`, `errors` and `export_anyway` as reports.bill_of_materials. Positions are from the board's user origin, as the Gerbers are; `absolute: true` measures from the board's absolute zero.", edits: false, effect: Reads,
    example: json!({"board": 0, "units": "mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, variant: Option<String>, units: Option<coppercraft_outjob::Units>, #[serde(default)] absolute: bool, export_anyway: Option<bool> }
        let a: A = params("reports.pick_place", v)?;
        let (variant, project, bill) = bill(s, a.board, a.variant, a.export_anyway)?;
        let b = &project.boards[a.board];
        let set = coppercraft_outjob::PnpSettings { units: a.units.unwrap_or(coppercraft_outjob::Units::Mm), absolute: a.absolute, ..Default::default() };
        // The table can be looked at; its files (export.pick_and_place, reports.export_csv) wait.
        let mut warnings: Vec<String> = super::needs::ready(s).err().map(|e| e.to_string()).into_iter().collect();
        let (columns, rows) = bill.pnp(b, &set, &mut warnings);
        let errors = bill.findings.iter().filter(|f| f.is_error()).count();
        Ok(json!({"columns": columns, "rows": rows, "warnings": warnings, "problems": bill.findings, "errors": errors, "variant": variant}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::{Value, json};

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s
    }

    fn sel(v: &Value) -> Value {
        json!({"in": "board", "board": 0, "id": v})
    }

    #[test]
    fn similar_tracks_are_found_and_widened_together() {
        let mut s = board();
        let t = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["2mm", 0], ["2mm", "2mm"]], "width": "0.25mm"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, "5mm"], ["2mm", "5mm"]], "width": "0.5mm"})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let first = sel(&t["ids"][0]);
        let r = s.run("edit.find_similar", json!({"item": first, "same": ["kind", "width"]})).unwrap();
        assert_eq!(r["count"], 2, "{r}");
        assert_eq!(r["props"]["layer"], "Top Layer");
        assert_eq!(s.selection.len(), 2);
        s.run("pcb.items.set", json!({"width": "0.4mm", "layer": "bottom"})).unwrap();
        let r = s.run("edit.find_similar", json!({"item": first, "same": ["kind", "width", "layer"], "select": false})).unwrap();
        assert_eq!(r["count"], 2);
        assert_eq!(r["props"]["width"], 400_000);
        assert_eq!(r["props"]["layer"], "Bottom Layer");
        // A via field on tracks is refused, and nothing changed.
        let e = s.run("pcb.items.set", json!({"hole": "0.2mm"})).unwrap_err().to_string();
        assert!(e.contains("vias"), "{e}");
        let r = s.run("edit.find_similar", json!({"item": first, "same": ["kind"], "select": false})).unwrap();
        assert_eq!(r["count"], 3, "all three tracks");
    }

    #[test]
    fn text_has_no_net_in_items_set() {
        let mut s = board();
        let t = s.run("pcb.place.text", json!({"board": 0, "at": [0, 0], "text": "HI"})).unwrap();
        let item = json!([sel(&t["id"])]);
        let before = serde_json::to_string(&s.project.boards[0]).unwrap();
        for command in ["pcb.items.set", "pcb.set_net"] {
            let e = s.run(command, json!({"items": item, "net": "GND"})).unwrap_err().to_string();
            assert!(e.contains("text") && e.contains("no net"), "{command}: {e}");
            assert_eq!(serde_json::to_string(&s.project.boards[0]).unwrap(), before, "{command} changes nothing");
        }
        s.run("pcb.items.set", json!({"items": item, "net": null})).unwrap_err();
        assert!(s.project.boards[0].items.iter().all(|i| i.net.is_none()));
    }

    #[test]
    fn find_similar_matches_a_pad_or_text_inside_a_part() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let r = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.set_param", json!({"sheet": 0, "id": r["id"], "name": "Value", "value": "10k"})).unwrap();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let (cid, pad, text) = {
            let b = &s.project.boards[0];
            let c = b.components.iter().find(|c| c.designator == "R1").unwrap();
            let pad = c.footprint.items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_))).unwrap().id.0;
            let text = c.footprint.items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Text(_))).map(|i| i.id.0);
            (c.id.0, pad, text)
        };
        let item = json!({"in": "part", "board": 0, "id": cid, "item": pad});
        let f = s.run("edit.find_similar", json!({"item": item, "same": ["kind"], "select": false})).unwrap();
        assert!(f["count"].as_u64().unwrap() >= 1, "{f}");
        assert_eq!(f["props"]["kind"], "Pad", "{f}");
        s.run("edit.select", json!({"items": [item]})).unwrap();
        let f = s.run("edit.find_similar", json!({"same": ["kind"], "select": false})).unwrap();
        assert!(f["count"].as_u64().unwrap() >= 1, "{f}");
        assert_eq!(f["props"]["kind"], "Pad", "{f}");
        if let Some(text) = text {
            let item = json!({"in": "part", "board": 0, "id": cid, "item": text});
            let f = s.run("edit.find_similar", json!({"item": item, "same": ["kind"], "select": false})).unwrap();
            assert!(f["count"].as_u64().unwrap() >= 1, "{f}");
            assert_eq!(f["props"]["kind"], "Text", "{f}");
        }
    }

    #[test]
    fn a_via_gets_a_new_size_and_net() {
        let mut s = board();
        let v = s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let it = json!([sel(&v["id"])]);
        assert!(s.run("pcb.items.set", json!({"items": it, "hole": "0.7mm"})).is_err(), "a hole wider than the via is refused");
        s.run("pcb.items.set", json!({"items": it, "diameter": "0.8mm", "hole": "0.4mm", "net": "GND"})).unwrap();
        let r = s.run("edit.find_similar", json!({"item": sel(&v["id"]), "select": false})).unwrap();
        assert_eq!(r["props"]["diameter"], 800_000);
        assert_eq!(r["props"]["net"], "GND");
        s.run("pcb.items.set", json!({"items": it, "net": null})).unwrap();
        let r = s.run("edit.find_similar", json!({"item": sel(&v["id"]), "select": false})).unwrap();
        assert_eq!(r["props"]["net"], "No Net");
    }

    #[test]
    fn solder_mask_settings_cover_or_open_a_via_and_a_pad() {
        use coppercraft_model::pcb::{Expansion, Kind, Sides, ViaMask};
        let mut s = board();
        let v = s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let p = s.run("pcb.place.pad", json!({"board": 0, "at": ["5mm", 0], "size": ["2mm", "2mm"], "hole": "1mm"})).unwrap();
        let items = json!([sel(&v["id"]), sel(&p["id"])]);
        let state = |s: &Session| {
            let b = &s.project.boards[0];
            let via = b.items.iter().find_map(|i| if let Kind::Via(v) = &i.kind { Some(v.mask) } else { None }).unwrap();
            let pad = b.items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind { Some(p.expansion) } else { None }).unwrap();
            (via, pad)
        };
        for (word, open) in [
            ("covered", Sides { top: false, bottom: false }),
            ("open_top", Sides { top: true, bottom: false }),
            ("open_bottom", Sides { top: false, bottom: true }),
            ("open", Sides { top: true, bottom: true }),
        ] {
            s.run("pcb.items.set", json!({"items": items, "mask": word})).unwrap();
            let (vm, pe) = state(&s);
            assert_eq!(vm.open, open, "{word}");
            assert_eq!(pe.tented, Sides { top: !open.top, bottom: !open.bottom }, "{word}");
        }
        s.run("pcb.items.set", json!({"items": items, "mask": "open_top", "mask_expansion": "-0.05mm"})).unwrap();
        let (vm, pe) = state(&s);
        assert_eq!((vm.open, vm.expansion), (Sides { top: true, bottom: false }, Some(-50_000)));
        assert_eq!((pe.tented, pe.mask), (Sides { top: false, bottom: true }, Some(-50_000)));
        s.run("edit.undo", json!({})).unwrap();
        let (vm, pe) = state(&s);
        assert_eq!((vm, pe), (ViaMask { open: Sides { top: true, bottom: true }, expansion: None, protection: None }, Expansion::default()), "undo brings back open with no expansion");
        s.run("pcb.items.set", json!({"items": items, "mask": "covered", "mask_expansion": "0.08mm"})).unwrap();
        let (vm, pe) = state(&s);
        assert_eq!((vm.expansion, pe.mask), (Some(80_000), Some(80_000)), "a covered item keeps its expansion");
        s.run("pcb.items.set", json!({"items": items, "mask_expansion": null})).unwrap();
        let (vm, pe) = state(&s);
        assert_eq!((vm.expansion, pe.mask), (None, None), "null goes back to the rules");
        assert_eq!((vm.open, pe.tented), (Sides { top: false, bottom: false }, Sides { top: true, bottom: true }), "covered keeps its sides");
        let smd = s.run("pcb.place.pad", json!({"board": 0, "at": ["9mm", 0], "size": ["1mm", "1mm"], "layer": "top"})).unwrap();
        for (word, covered) in [("covered", true), ("open_top", false), ("open_bottom", true), ("open", false)] {
            s.run("pcb.items.set", json!({"items": [sel(&smd["id"])], "mask": word})).unwrap();
            let tented = s.project.boards[0].items.iter().rev().find_map(|i| if let Kind::Pad(p) = &i.kind && p.hole.is_none() { Some(p.expansion.tented) } else { None }).unwrap();
            assert_eq!(tented, Sides { top: covered, bottom: false }, "a top pad, {word}");
        }
        let before = serde_json::to_string(&s.project.boards[0]).unwrap();
        let e = s.run("pcb.items.set", json!({"items": items, "mask": "bare"})).unwrap_err().to_string();
        assert!(e.contains("covered") && e.contains("open_top") && e.contains("open_bottom") && e.contains("open"), "{e}");
        assert_eq!(serde_json::to_string(&s.project.boards[0]).unwrap(), before, "a wrong word changes nothing");
    }

    #[test]
    fn via_protection_sets_the_ipc_4761_type_and_the_mask() {
        use coppercraft_model::pcb::{Kind, Sides, ViaMask, ViaProtection};
        let mut s = board();
        let v = s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let items = json!([sel(&v["id"])]);
        let mask = |s: &Session| s.project.boards[0].items.iter().find_map(|i| if let Kind::Via(v) = &i.kind { Some(v.mask) } else { None }).unwrap();
        let open = Sides { top: true, bottom: true };
        let covered = Sides { top: false, bottom: false };
        s.run("pcb.items.set", json!({"items": items, "mask": "open"})).unwrap();
        s.run("pcb.items.set", json!({"items": items, "protection": "type VI-b"})).unwrap();
        assert_eq!(mask(&s), ViaMask { open: covered, expansion: None, protection: Some(ViaProtection::VIb) });
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(mask(&s), ViaMask { open, expansion: None, protection: None }, "undo brings the old value back");
        s.run("pcb.items.set", json!({"items": items, "protection": "Ia"})).unwrap();
        assert_eq!(mask(&s), ViaMask { open: Sides { top: false, bottom: true }, expansion: None, protection: Some(ViaProtection::Ia) });
        s.run("edit.undo", json!({})).unwrap();
        s.run("pcb.items.set", json!({"items": items, "protection": "VII"})).unwrap();
        assert_eq!(mask(&s), ViaMask { open, expansion: None, protection: Some(ViaProtection::VII) }, "VII leaves an open via open");
        s.run("pcb.items.set", json!({"items": items, "protection": null})).unwrap();
        assert_eq!(mask(&s), ViaMask { open, expansion: None, protection: None }, "null clears the type and keeps the openings");
        s.run("pcb.items.set", json!({"items": items, "protection": "VIb"})).unwrap();
        let r = s.run("pcb.items.set", json!({"items": items, "mask": "open"})).unwrap();
        assert_eq!(mask(&s), ViaMask { open, expansion: None, protection: None });
        let w = r["warnings"].as_array().unwrap();
        assert!(w.iter().any(|t| t.as_str().is_some_and(|t| t.contains("VIb") && t.contains("closed on both sides") && t.contains("taken off"))), "{r}");
        let before = serde_json::to_string(&s.project.boards[0]).unwrap();
        let e = s.run("pcb.items.set", json!({"items": items, "protection": "xyz"})).unwrap_err().to_string();
        assert!(e.contains("IPC-4761") && e.contains("\"xyz\""), "{e}");
        assert_eq!(serde_json::to_string(&s.project.boards[0]).unwrap(), before, "an unknown word changes nothing");
        let p = s.run("pcb.place.pad", json!({"board": 0, "at": ["5mm", 0], "size": ["2mm", "2mm"], "hole": "1mm"})).unwrap();
        let e = s.run("pcb.items.set", json!({"items": [sel(&p["id"])], "protection": "VII"})).unwrap_err().to_string();
        assert!(e.contains("vias"), "{e}");
    }

    #[test]
    fn every_properties_field_has_a_setting() {
        use coppercraft_model::{geom::pt, pcb};
        let mut s = board();
        let t = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["2mm", 0]], "width": "0.25mm"})).unwrap();
        let v = s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let a = s.run("pcb.place.arc", json!({"board": 0, "centre": [0, 0], "radius": "1mm", "start": 0, "end": 90})).unwrap();
        let smd = s.run("pcb.place.pad", json!({"board": 0, "at": ["5mm", 0]})).unwrap();
        let th = s.run("pcb.place.pad", json!({"board": 0, "at": ["9mm", 0], "size": ["2mm", "2mm"], "hole": "1mm"})).unwrap();
        let one = |id: &Value| json!([sel(id)]);
        s.run("pcb.items.set", json!({"items": one(&t["ids"][0]), "start": ["1mm", "1mm"], "end": ["3mm", "1mm"]})).unwrap();
        s.run("pcb.items.set", json!({"items": one(&v["id"]), "at": ["1mm", "2mm"], "from": "top", "to": "bottom"})).unwrap();
        s.run("pcb.items.set", json!({"items": one(&a["id"]), "centre": ["1mm", 0], "radius": "2mm", "start_angle": 90, "end_angle": 270})).unwrap();
        s.run("pcb.items.set", json!({"items": one(&smd["id"]), "at": ["6mm", 0], "angle": 45, "name": "TP1", "shape": "rect", "layer": "bottom"})).unwrap();
        s.run("pcb.items.set", json!({"items": one(&th["id"]), "hole": "1.2mm", "plated": false})).unwrap();
        let b = &s.project.boards[0];
        let kind = |id: &Value| &b.items.iter().find(|i| i.id.0 == id.as_u64().unwrap()).unwrap().kind;
        assert!(matches!(kind(&t["ids"][0]), pcb::Kind::Track { a, b: e, .. } if *a == pt(1_000_000, 1_000_000) && *e == pt(3_000_000, 1_000_000)));
        assert!(matches!(kind(&v["id"]), pcb::Kind::Via(v) if v.at == pt(1_000_000, 2_000_000)));
        assert!(matches!(kind(&a["id"]), pcb::Kind::Arc { arc, .. } if arc.radius == 2_000_000 && arc.start == 90.0 && arc.sweep == 180.0), "{:?}", kind(&a["id"]));
        assert!(matches!(kind(&smd["id"]), pcb::Kind::Pad(p) if p.name == "TP1" && p.angle == 45.0 && p.shape == pcb::PadShape::Rect && p.layer != pcb::Layer::Copper(0)));
        assert!(matches!(kind(&th["id"]), pcb::Kind::Pad(p) if p.hole.as_ref().is_some_and(|h| h.diameter == 1_200_000 && !h.plated)));
        // Refusals name the fix, and change nothing.
        for (id, p, want) in [
            (&t["ids"][0], json!({"start": ["3mm", "1mm"]}), "no length"),
            (&v["id"], json!({"to": "top"}), "same layer"),
            (&th["id"], json!({"hole": "3mm"}), "smaller than the pad"),
            (&th["id"], json!({"layer": "bottom"}), "pads without a hole"),
            (&smd["id"], json!({"plated": true}), "pads with a hole"),
        ] {
            let mut p = p;
            p["items"] = one(id);
            let e = s.run("pcb.items.set", p).unwrap_err().to_string();
            assert!(e.contains(want), "{e}");
        }
    }

    #[test]
    fn find_similar_matches_schematic_fonts_and_styles_across_sheets() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "B"})).unwrap();
        let mut ids = vec![];
        for (sheet, font, angle) in [(0, "Inter", 22.1), (0, "stroke", 22.1), (1, "Inter", 22.4)] {
            ids.push(s.run("sch.place.net_label", json!({"sheet": sheet, "at": [0, 0], "text": "X", "font": font, "angle": angle})).unwrap()["id"].clone());
        }
        let item = json!({"in": "sheet", "sheet": 0, "id": ids[0]});
        let f = s.run("edit.find_similar", json!({"item": item, "same": ["kind", "font"], "select": false})).unwrap();
        assert_eq!((f["count"].as_u64(), f["props"]["font"].as_str()), (Some(1), Some("Inter")));
        let f = s.run("edit.find_similar", json!({"item": item, "same": ["kind", "font"], "sheets": [0, 1], "select": false})).unwrap();
        assert_eq!(f["count"], 2);
        assert_eq!(f["items"][1]["sheet"], 1);
        let f = s.run("edit.find_similar", json!({"item": item, "same": ["kind", "font"], "different": ["rotation"], "sheets": [0, 1], "select": false})).unwrap();
        assert_eq!(f["count"], 1);
        assert_eq!(f["items"][0]["id"], ids[2]);
        let f = s.run("edit.find_similar", json!({"item": item, "same": ["kind", "text"], "different": ["font"], "sheets": [1]})).unwrap();
        assert_eq!((f["count"].as_u64(), f["expression"].as_str()), (Some(1), Some("ObjectKind = 'Net Label' and Name = 'X'")), "{f:#}");
        assert_eq!(f["items"][0]["id"], ids[1]);
        let q = s.run("sch.select.query", json!({"query": f["expression"], "select": false})).unwrap();
        assert_eq!(q["count"], 3, "{q:#}");
        s.run("edit.find_similar", json!({"item": item, "same": ["kind", "font"], "add": true})).unwrap();
        assert_eq!(s.selection.len(), 2, "Clear Existing off keeps the earlier match");
        let gnd = s.run("sch.place.power_port", json!({"sheet": 0, "at": [0, 0], "net": "GND", "style": "power_ground"})).unwrap()["id"].clone();
        let f = s.run("edit.find_similar", json!({"item": {"in": "sheet", "sheet": 0, "id": gnd}, "same": ["style"], "select": false})).unwrap();
        assert_eq!((f["count"].as_u64(), f["props"]["style"].as_str()), (Some(1), Some("power_ground")));
    }

    #[test]
    fn the_bom_and_pick_place_list_the_board_parts() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for d in ["R1", "R2"] {
            let r = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": d})).unwrap();
            let id = r["id"].as_u64().unwrap();
            s.run("sch.set_param", json!({"sheet": 0, "id": id, "name": "Value", "value": "10k"})).unwrap();
        }
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let b = s.run("reports.bill_of_materials", json!({})).unwrap();
        assert_eq!(b["rows"].as_array().unwrap().len(), 1, "{b}");
        assert_eq!(b["rows"][0][0], "R1, R2");
        assert_eq!(b["rows"][0][4], "2");
        let p = s.run("reports.pick_place", json!({"units": "mil"})).unwrap();
        assert_eq!(p["rows"].as_array().unwrap().len(), 2);
        assert_eq!(p["columns"][0], "Designator");
        let r = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R3"})).unwrap();
        let f = s.run("edit.find_similar", json!({"item": {"in": "sheet", "sheet": 0, "id": r["id"]}, "same": ["kind", "lib_ref"], "select": false})).unwrap();
        assert_eq!(f["count"], 3);
    }

    #[test]
    fn a_value_given_when_placing_shows_in_the_bom() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "4k7"})).unwrap();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let b = s.run("reports.bill_of_materials", json!({})).unwrap();
        assert!(b["rows"][0].as_array().unwrap().iter().any(|c| c == "4k7"), "{b}");
    }

    #[test]
    fn a_multi_unit_part_is_one_bom_line_per_package() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for i in 0..4 {
            s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": [format!("{}mil", 1000 + 1500 * i), "2000mil"]})).unwrap();
        }
        s.run("sch.tools.annotate", json!({})).unwrap();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let b = s.run("reports.bill_of_materials", json!({"group": false})).unwrap();
        let rows = b["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "four units are two packages: {b}");
        assert!(rows.iter().all(|r| !r[0].as_str().unwrap().contains('A')), "no U1A in the BOM: {b}");
        let g = s.run("reports.bill_of_materials", json!({})).unwrap();
        assert_eq!(g["rows"].as_array().unwrap().len(), 1);
        assert_eq!(g["rows"][0][4], "2", "quantity counts packages: {g}");
        let p = s.run("reports.pick_place", json!({"units": "mil"})).unwrap();
        assert_eq!(p["rows"].as_array().unwrap().len(), 2, "one placement per package");
    }
}
