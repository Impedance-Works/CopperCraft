//! Edits of a board, written into its KiCad file.

use super::item::{Log, Piece, Writer, faced, object};
use super::merge::{ten, with, without};
use super::part;
use crate::layers::{FIXED_LAYERS, LayerMap};
use crate::pcb::{BoardItems, drawn};
use crate::project::outline::{ends, near};
pub(super) use crate::project::outline::same_edge;
use crate::sexpr::{Doc, Edits, Node, Ref, node};
use crate::util::{mm, sanitize};
use coppercraft_model::geom::{BoardPlacement, Point};
use coppercraft_model::pcb::{Board, Component, Edge, Item, KeptOut, Kind, Layer, Pour, RegionKind};
use coppercraft_model::{Id, Origin};
use std::collections::{HashMap, HashSet};

/// Which KiCad object a thing of ours is, and which piece of it.
pub(super) type Key = (String, u32);

pub(super) fn key(o: &Option<Origin>) -> Option<Key> {
    o.as_ref().filter(|o| !o.stream.is_empty()).map(|o| (o.stream.clone(), o.index))
}

/// The lists of a node that have a KiCad id, by that id.
pub(super) fn nodes_by_uuid<'a>(lists: impl Iterator<Item = Ref<'a>>) -> HashMap<String, Vec<Ref<'a>>> {
    let mut out: HashMap<String, Vec<Ref<'a>>> = HashMap::new();
    for n in lists {
        if let Some(u) = n.value("uuid") {
            out.entry(u.into_owned()).or_default().push(n);
        }
    }
    out
}

/// Every KiCad id in a board text, top-level objects and those of its parts.
pub(super) fn uuids_in(root: Ref) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut note = |n: Ref| {
        if let Some(u) = n.value("uuid") {
            out.insert(u.into_owned());
        }
    };
    for n in root.lists() {
        note(n);
        if n.head() == "footprint" {
            n.lists().for_each(&mut note);
        }
    }
    out
}

/// The KiCad ids that more than one object has, top-level or in a part.
pub(super) fn duplicate_uuids(root: Ref) -> HashSet<String> {
    let (mut seen, mut twice) = (HashSet::new(), HashSet::new());
    let mut note = |n: Ref| {
        if let Some(u) = n.value("uuid") {
            let u = u.into_owned();
            if !seen.insert(u.clone()) {
                twice.insert(u);
            }
        }
    };
    for n in root.lists() {
        note(n);
        if n.head() == "footprint" {
            n.lists().for_each(&mut note);
        }
    }
    twice
}

/// The list heads that hold an id, net or setting rather than where or what shape a thing is.
const NOT_SHAPE: &[&str] = &["uuid", "tstamp", "net", "net_name", "locked", "tenting", "pintype", "render_cache", "teardrops", "fill", "priority", "property", "fp_text", "fp_text_box", "model", "attr", "tags", "descr", "path", "sheetfile", "sheetname"];

/// What a node says of its place and shape, without its id, net or other settings.
pub(super) fn shape_key(n: &Node) -> String {
    match n {
        Node::Atom(s) => match s.parse::<f64>() {
            Ok(v) if v.is_finite() => format!("n{}", crate::sexpr::fmt_num(v)),
            _ => format!("a{s:?}"),
        },
        Node::Str(s) => format!("s{s:?}"),
        Node::List(v) => {
            let mut out = String::from("(");
            for c in v {
                if c.head().is_some_and(|h| NOT_SHAPE.contains(&h)) {
                    continue;
                }
                out.push_str(&shape_key(c));
                out.push(' ');
            }
            out.push(')');
            out
        }
    }
}

/// The layer field of a zone: whether it is `layers`, and the layer names it gives.
/// None when it has no single well-formed `layer` or `layers` field.
fn zone_layers(n: &Node) -> Option<(bool, Vec<String>)> {
    let Node::List(v) = n else { return None };
    let mut specs = v.iter().filter(|c| matches!(c.head(), Some("layer") | Some("layers")));
    let spec = specs.next()?;
    if specs.next().is_some() {
        return None;
    }
    let plural = spec.head() == Some("layers");
    let Node::List(parts) = spec else { return None };
    let names: Option<Vec<String>> = parts.iter().skip(1).map(|c| c.text().map(str::to_string)).collect();
    let names = names?;
    if names.is_empty() || (!plural && names.len() != 1) {
        return None;
    }
    Some((plural, names))
}

/// Whether two zones name the same layers, allowing `(layer "F.Cu")` and `(layers "F.Cu")` for one
/// plain layer and any order of a `layers` list. Wildcards and a stack are only equal to the same
/// kind of `layers` list.
fn same_zone_layers(model: &Node, raw: &Node) -> bool {
    let (Some((m_plural, m)), Some((r_plural, r))) = (zone_layers(model), zone_layers(raw)) else { return false };
    if m_plural != r_plural {
        let (plural, single) = if m_plural { (m, r) } else { (r, m) };
        return plural.len() == 1 && single.len() == 1 && plural[0] == single[0] && !plural[0].contains('*') && !plural[0].contains('&');
    }
    let (mut m, mut r) = (m, r);
    m.sort();
    r.sort();
    m == r
}

fn zone_name_default(zone: &Node, name: &Node) -> bool {
    zone.head() == Some("zone")
        && name.head() == Some("name")
        && (name.arg(0) == Some("") || (name.arg(0) == Some("keepout") && zone.find("keepout").is_some()))
}

fn zone_name_generated(zone: &Node, name: &Node) -> bool {
    zone.head() == Some("zone") && name.head() == Some("name") && name.arg(0) == Some("keepout") && zone.find("keepout").is_some()
}

fn zone_keepout(n: &Node) -> bool {
    n.head() == Some("zone") && n.find("keepout").is_some()
}

fn zone_teardrop(n: &Node) -> bool {
    n.head() == Some("zone") && n.find("attr").is_some_and(|a| a.find("teardrop").is_some())
}

/// Keepout restrictions stored in the model. A permission that the file leaves out is `allowed`, as
/// KiCad and our reader take it. Footprints are not in the model: the writer's default is only a
/// guess, so the raw file's setting is left alone.
pub(super) const KEEPOUT_PERMISSIONS: [&str; 4] = ["tracks", "vias", "pads", "copperpour"];

/// Whether a keepout forbids `kind`: `Some(true)` for `not_allowed`, `Some(false)` for `allowed` or
/// a field left out, and `None` when a field is malformed or duplicated with different values.
pub(super) fn keepout_forbids(keepout: &Node, kind: &str) -> Option<bool> {
    let mut forbids = None;
    for p in keepout.find_all(kind) {
        let Node::List(v) = p else { return None };
        if v.len() != 2 {
            return None;
        }
        let value = match p.arg(0) {
            Some("allowed") => false,
            Some("not_allowed") => true,
            _ => return None,
        };
        if forbids.is_some_and(|f| f != value) {
            return None;
        }
        forbids = Some(value);
    }
    Some(forbids.unwrap_or(false))
}

/// Whether two keepout fields forbid the same kinds. A malformed or conflicting permission cannot
/// match anything: do not guess whether it allows or forbids.
fn keepout_permissions_match(model: &Node, raw: &Node) -> bool {
    KEEPOUT_PERMISSIONS.iter().all(|kind| match (keepout_forbids(model, kind), keepout_forbids(raw, kind)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    })
}

/// Whether two `keepout` fields match. The footprints flag is not kept in our model, so its raw
/// value stays as written and is not compared; every copper kind that is kept out still is.
fn keepout_matches(model: &Node, raw: &Node) -> bool {
    if model.head() != Some("keepout") || raw.head() != Some("keepout") {
        return false;
    }
    if !keepout_permissions_match(model, raw) {
        return false;
    }
    let Node::List(m) = model else { return false };
    for c in m.iter().skip(1) {
        let Some(h) = c.head() else { return false };
        if h == "footprints" || KEEPOUT_PERMISSIONS.contains(&h) {
            continue;
        }
        let model_children: Vec<&Node> = m.iter().filter(|n| n.head() == Some(h)).collect();
        let raw_children: Vec<&Node> = raw.find_all(h).collect();
        if raw_children.len() != model_children.len() || model_children.iter().zip(&raw_children).any(|(a, b)| !shape_matches(a, b)) {
            return false;
        }
    }
    true
}

/// The raw `hatch` fields of a zone, in comparable text.
fn pour_hatch(n: &Node) -> Vec<String> {
    let mut out: Vec<String> = n.find_all("hatch").map(shape_key).collect();
    out.sort();
    out
}

/// The points of the one `(pts ..)` ring of a fill polygon, without repeats at the join.
/// None when the polygon is missing its ring, has more than one, or is not a polygon.
fn ring_points(n: &Node) -> Option<Vec<String>> {
    let mut all = n.find_all("pts");
    let pts = all.next()?;
    if all.next().is_some() {
        return None;
    }
    let Node::List(v) = pts else { return None };
    let mut out: Vec<String> = vec![];
    for c in v.iter().skip(1) {
        if c.head() != Some("xy") {
            return None;
        }
        let p = shape_key(c);
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    (out.len() >= 3).then_some(out)
}

/// The least rotation of a ring, so equal rings written from another corner have one form.
fn least_rotation(ring: &[String]) -> Vec<String> {
    let n = ring.len();
    let (mut i, mut j, mut k) = (0, 1, 0);
    while i < n && j < n && k < n {
        match ring[(i + k) % n].cmp(&ring[(j + k) % n]) {
            std::cmp::Ordering::Equal => k += 1,
            std::cmp::Ordering::Greater => {
                i += k + 1;
                if i <= j {
                    i = j + 1;
                }
                k = 0;
            }
            std::cmp::Ordering::Less => {
                j += k + 1;
                if j <= i {
                    j = i + 1;
                }
                k = 0;
            }
        }
    }
    let start = i.min(j);
    ring[start..].iter().chain(ring[..start].iter()).cloned().collect()
}

/// A ring in one form, whichever corner and direction it was written from.
fn canonical_ring(ring: &[String]) -> Vec<String> {
    let forward = least_rotation(ring);
    let reversed: Vec<String> = ring.iter().rev().cloned().collect();
    let backward = least_rotation(&reversed);
    if forward <= backward { forward } else { backward }
}

/// Whether two rings trace the same polygon, from another corner or the other way round.
fn same_ring(a: &[String], b: &[String]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    a == b || canonical_ring(a) == canonical_ring(b)
}

/// Whether two poured fill polygons hold the same copper, though KiCad and our geometry may start
/// the ring from another corner or run it the other way round.
fn filled_polygon_matches(model: &Node, raw: &Node, ignore_pour_hatch: bool) -> bool {
    if model.head() != Some("filled_polygon") || raw.head() != Some("filled_polygon") {
        return false;
    }
    let (Node::List(m), Node::List(r)) = (model, raw) else { return false };
    let (Some(a), Some(b)) = (ring_points(model), ring_points(raw)) else { return false };
    if !same_ring(&a, &b) {
        return false;
    }
    let mut heads: Vec<&str> = vec![];
    for h in m.iter().filter_map(|c| c.head()).filter(|h| *h != "pts" && !NOT_SHAPE.contains(h)) {
        if !heads.iter().any(|k| *k == h) {
            heads.push(h);
        }
    }
    heads.into_iter().all(|h| {
        let mc: Vec<&Node> = m.iter().filter(|c| c.head() == Some(h)).collect();
        let rc: Vec<&Node> = r.iter().filter(|c| c.head() == Some(h)).collect();
        mc.len() == rc.len() && mc.iter().zip(&rc).all(|(a, b)| shape_matches_with(a, b, ignore_pour_hatch))
    })
}

/// Whether two KiCad nodes say the same shape. Fields that the raw node has and our writer does
/// not are unknown to us and are left out. Known fields must be there, except defaults our writer
/// always adds and KiCad may leave out. A region's (rule area or teardrop) hatch, min_thickness,
/// connect_pads and filled_areas_thickness are not kept in our model, nor is a keepout's
/// footprints flag: those raw settings stay as written and are not compared. An ordinary pour's
/// hatch is compared, so pours that differ only in it are not matched as one; matching duplicate
/// pours ignores the model's hatch and checks that their raw hatches agree instead.
fn shape_matches(model: &Node, raw: &Node) -> bool {
    shape_matches_with(model, raw, false)
}

fn shape_matches_with(model: &Node, raw: &Node, ignore_pour_hatch: bool) -> bool {
    match (model, raw) {
        (Node::Atom(_), Node::Atom(_)) | (Node::Str(_), Node::Str(_)) => shape_key(model) == shape_key(raw),
        (Node::List(m), Node::List(r)) => {
            let model_words: Vec<&Node> = m.iter().filter(|c| !matches!(c, Node::List(_))).collect();
            let raw_words: Vec<&Node> = r.iter().filter(|c| !matches!(c, Node::List(_))).collect();
            if model_words.len() != raw_words.len() || model_words.iter().zip(&raw_words).any(|(a, b)| !shape_matches_with(a, b, ignore_pour_hatch)) {
                return false;
            }
            let zone = model.head() == Some("zone") && raw.head() == Some("zone");
            if zone && !same_zone_layers(model, raw) {
                return false;
            }
            let rule_area = zone && zone_keepout(model);
            let teardrop = zone && zone_teardrop(model);
            if zone && (rule_area != zone_keepout(raw) || teardrop != zone_teardrop(raw)) {
                return false;
            }
            let keepout = model.head() == Some("keepout") && raw.head() == Some("keepout");
            if keepout && !keepout_permissions_match(model, raw) {
                return false;
            }
            let mut heads: Vec<String> = vec![];
            for h in m.iter().filter_map(|c| c.head()).filter(|h| !NOT_SHAPE.contains(h)) {
                if !heads.iter().any(|k| k == h) {
                    heads.push(h.to_string());
                }
            }
            let stroke = model.head() == Some("stroke");
            for h in heads {
                if zone && matches!(h.as_str(), "layer" | "layers") {
                    continue;
                }
                if zone && (rule_area || teardrop) && matches!(h.as_str(), "hatch" | "min_thickness" | "connect_pads" | "filled_areas_thickness") {
                    continue;
                }
                if zone && ignore_pour_hatch && h == "hatch" && !rule_area && !teardrop {
                    continue;
                }
                if keepout && (KEEPOUT_PERMISSIONS.contains(&h.as_str()) || h == "footprints") {
                    continue;
                }
                let model_children: Vec<&Node> = m.iter().filter(|c| c.head() == Some(h.as_str())).collect();
                let raw_children: Vec<&Node> = r.iter().filter(|c| c.head() == Some(h.as_str())).collect();
                if zone && h == "keepout" {
                    if raw_children.len() != model_children.len() || model_children.iter().zip(&raw_children).any(|(a, b)| !keepout_matches(a, b)) {
                        return false;
                    }
                    continue;
                }
                if zone && h == "filled_polygon" {
                    if raw_children.len() != model_children.len() || model_children.iter().zip(&raw_children).any(|(a, b)| !filled_polygon_matches(a, b, ignore_pour_hatch)) {
                        return false;
                    }
                    continue;
                }
                if raw_children.is_empty() {
                    let default = (h == "filled_areas_thickness" && model_children.iter().all(|c| c.arg(0) == Some("no")))
                        || model_children.iter().all(|c| zone_name_default(model, c));
                    if default {
                        continue;
                    }
                    return false;
                }
                let changed = model_children.len() != raw_children.len()
                    || model_children.iter().zip(&raw_children).any(|(a, b)| {
                        let default_stroke = stroke && h == "type" && a.arg(0) == Some("solid") && b.arg(0) == Some("default");
                        !default_stroke && !zone_name_generated(model, a) && !shape_matches_with(a, b, ignore_pour_hatch)
                    });
                if changed {
                    return false;
                }
            }
            true
        }
        _ => false,
    }
}

/// Each group's matching raw indices, or None when a group has not as many matches as it has
/// shapes or two different model shapes could take the same raw shape.
fn candidate_groups(groups: &[Vec<usize>], raw_len: usize, fits: impl Fn(usize, usize) -> bool) -> Option<Vec<Vec<usize>>> {
    let mut out: Vec<Vec<usize>> = Vec::with_capacity(groups.len());
    for group in groups {
        let candidates: Vec<usize> = (0..raw_len).filter(|&i| fits(group[0], i)).collect();
        if candidates.len() != group.len() || out.iter().any(|taken| taken.iter().any(|i| candidates.contains(i))) {
            return None;
        }
        out.push(candidates);
    }
    Some(out)
}

/// Whether each model shape finds a raw shape of its own, with the same count of each shape.
/// Identical model shapes are grouped and matched by count, so many equal shapes do not branch.
fn shapes_match(model: &[Node], raw: &[Node]) -> bool {
    if model.len() != raw.len() {
        return false;
    }
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    for (at, shape) in model.iter().enumerate() {
        let key = shape_key(shape);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, group)) => group.push(at),
            None => groups.push((key, vec![at])),
        }
    }
    let groups: Vec<Vec<usize>> = groups.into_iter().map(|(_, group)| group).collect();
    candidate_groups(&groups, raw.len(), |at, i| shape_matches(&model[at], &raw[i])).is_some()
}

/// Whether two items are the same object, but for the ids and origins that tell them apart.
fn same_item_besides_id(a: &Item, b: &Item) -> bool {
    let kind = match (&a.kind, &b.kind) {
        (Kind::Pour(p), Kind::Pour(q)) => {
            let (mut p, mut q) = (p.clone(), q.clone());
            (p.poured, q.poured) = (0, 0);
            p == q
        }
        (p, q) => p == q,
    };
    a.net == b.net && kind
}

/// Whether two parts are the same object, but for the ids and origins that tell them apart.
fn same_component_besides_id(a: &Component, b: &Component) -> bool {
    a.designator == b.designator
        && a.placement == b.placement
        && a.footprint.name == b.footprint.name
        && a.footprint.description == b.footprint.description
        && a.footprint.bodies == b.footprint.bodies
        && a.params == b.params
        && a.unique_id == b.unique_id
        && a.locked == b.locked
        && a.part == b.part
        && a.footprint.items.len() == b.footprint.items.len()
        && a.footprint.items.iter().zip(&b.footprint.items).all(|(a, b)| same_item_besides_id(a, b))
}

/// An object that shares its KiCad id with another, and the thing of ours it is.
pub(super) struct DupItem<'a, 'd> {
    pub node: Ref<'d>,
    pub old: &'a Item,
    pub new: Option<&'a Item>,
}

/// Match the objects that share `uuid` to the nodes that have it by their shape. None when any of
/// them has no shape of its own to tell it apart, or when identical ones are changed unequally.
pub(super) fn duplicate_items<'a, 'd>(w: &dyn Writer, nodes: &[Ref<'d>], uuid: &str, was: impl Iterator<Item = &'a Item>, now: impl Iterator<Item = &'a Item>) -> Option<Vec<DupItem<'a, 'd>>> {
    let old: Vec<&'a Item> = was.filter(|i| i.origin.as_ref().is_some_and(|o| o.stream == uuid)).collect();
    if old.is_empty() || old.len() != nodes.len() {
        return None;
    }
    let mut old_keys = HashSet::new();
    for &i in &old {
        if !old_keys.insert(key(&i.origin)?) {
            return None;
        }
    }
    let now_list: Vec<&'a Item> = now.filter(|i| i.origin.as_ref().is_some_and(|o| o.stream == uuid)).collect();
    let mut now_keys: HashMap<Key, &'a Item> = HashMap::new();
    for &i in &now_list {
        let k = key(&i.origin)?;
        if !old_keys.contains(&k) || now_keys.insert(k, i).is_some() {
            return None;
        }
    }
    let rendered: Vec<Node> = old.iter().map(|i| {
        let mut ns = w.nodes(false, i);
        if ns.len() != 1 {
            return None;
        }
        ns.pop()
    }).collect::<Option<_>>()?;
    let shapes: Vec<String> = rendered.iter().map(shape_key).collect();
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    for (at, shape) in shapes.iter().enumerate() {
        match groups.iter_mut().find(|(k, _)| k == shape) {
            Some((_, group)) => group.push(at),
            None => groups.push((shape.clone(), vec![at])),
        }
    }
    let groups: Vec<Vec<usize>> = groups.into_iter().map(|(_, group)| group).collect();
    let raw_nodes: Vec<Node> = nodes.iter().map(|n| n.to_node()).collect();
    let candidates: Vec<Vec<usize>> = candidate_groups(&groups, raw_nodes.len(), |at, i| shape_matches_with(&rendered[at], &raw_nodes[i], true))?;
    for (group, found) in groups.iter().zip(&candidates) {
        let model = &rendered[group[0]];
        let ordinary_pour = model.head() == Some("zone") && !zone_keepout(model) && !zone_teardrop(model);
        if ordinary_pour && found.len() > 1 {
            let hatch = pour_hatch(&raw_nodes[found[0]]);
            if found.iter().any(|&i| pour_hatch(&raw_nodes[i]) != hatch) {
                return None;
            }
        }
    }
    let mut out = Vec::with_capacity(old.len());
    for (group, candidates) in groups.into_iter().zip(candidates) {
        if group.len() == 1 {
            let old_item = old[group[0]];
            let new = key(&old_item.origin).and_then(|k| now_keys.get(&k).copied());
            out.push(DupItem { node: nodes[candidates[0]], old: old_item, new });
            continue;
        }
        let first = old[group[0]];
        if group.iter().any(|&i| !same_item_besides_id(old[i], first)) {
            return None;
        }
        let mut pairs: Vec<(&'a Item, &'a Item)> = Vec::with_capacity(group.len());
        for &i in &group {
            let old_item = old[i];
            let new_item = key(&old_item.origin).and_then(|k| now_keys.get(&k).copied())?;
            pairs.push((old_item, new_item));
        }
        if pairs.iter().any(|p| !same_item_besides_id(p.1, pairs[0].1)) {
            return None;
        }
        pairs.sort_by_key(|p| key(&p.0.origin).unwrap_or_default());
        for (at, &node_at) in candidates.iter().enumerate() {
            let (old_item, new_item) = pairs[at];
            out.push(DupItem { node: nodes[node_at], old: old_item, new: Some(new_item) });
        }
    }
    Some(out)
}

/// A part that shares its KiCad id with another, and the part of ours it is.
pub(super) struct DupPart<'a, 'd> {
    pub node: Ref<'d>,
    pub old: &'a Component,
    pub new: Option<&'a Component>,
}

/// What of a group of objects that share one KiCad id was changed here, when their shapes cannot
/// tell them apart. None when they are as they were read.
fn group_change<'a, T: PartialEq + 'a>(
    uuid: &str,
    old: impl Iterator<Item = &'a T>,
    new: impl Iterator<Item = &'a T>,
    origin: impl Fn(&T) -> Option<Key>,
    name: impl Fn(&T) -> String,
) -> Option<String> {
    let mut old: Vec<(Key, &'a T)> = old
        .filter_map(|t| {
            let k = origin(t)?;
            if k.0 == uuid { Some((k, t)) } else { None }
        })
        .collect();
    old.sort_by(|a, b| a.0.cmp(&b.0));
    let mut new: Vec<(Key, &'a T)> = new
        .filter_map(|t| {
            let k = origin(t)?;
            if k.0 == uuid { Some((k, t)) } else { None }
        })
        .collect();
    new.sort_by(|a, b| a.0.cmp(&b.0));
    if old.len() != new.len() {
        for (k, t) in &old {
            if !new.iter().any(|(n, _)| n == k) {
                return Some(name(*t));
            }
        }
        for (k, t) in &new {
            if !old.iter().any(|(n, _)| n == k) {
                return Some(name(*t));
            }
        }
        return old.first().or_else(|| new.first()).map(|(_, t)| name(*t));
    }
    for ((ka, a), (kb, b)) in old.iter().zip(&new) {
        if ka != kb || *a != *b {
            return Some(name(if ka == kb { *b } else { *a }));
        }
    }
    None
}

/// What of the board items that share a KiCad id was changed here, when their shapes cannot tell
/// them apart.
pub(super) fn item_group_change<'a>(uuid: &str, old: impl Iterator<Item = &'a Item>, new: impl Iterator<Item = &'a Item>) -> Option<String> {
    group_change(uuid, old, new, |i| key(&i.origin), super::compare::describe)
}

/// What of the parts that share a KiCad id was changed here, when their places and shapes cannot
/// tell them apart.
fn part_group_change<'a>(uuid: &str, old: impl Iterator<Item = &'a Component>, new: impl Iterator<Item = &'a Component>) -> Option<String> {
    group_change(uuid, old, new, |c| key(&c.origin), |c| if c.designator.is_empty() { c.footprint.name.clone() } else { c.designator.clone() })
}

/// The place a footprint node has in the file.
fn node_placement(n: Ref) -> Option<BoardPlacement> {
    let at = n.find("at")?;
    let point = coppercraft_model::geom::Point { x: at.nm(0)?, y: -at.nm(1)? };
    Some(BoardPlacement { at: point, rotation: at.num(2).unwrap_or(0.0).rem_euclid(360.0), mirror: n.value("layer").as_deref() == Some("B.Cu") })
}

/// What a footprint node draws, without its fields, id or model.
fn raw_part_shapes(n: Ref) -> Vec<Node> {
    n.lists().filter(|c| {
        let h = c.head();
        h.starts_with("fp_") && !matches!(h, "fp_text" | "fp_text_box") || matches!(h, "pad" | "zone" | "table" | "dimension")
    }).map(|c| c.to_node()).collect()
}

/// The name of a footprint node, without its library.
fn raw_part_name(n: Ref) -> String {
    let name = n.word(0).into_owned();
    name.rsplit_once(':').map_or(name.as_str(), |(_, n)| n).to_string()
}

/// Whether a footprint node is `c`, by its place, name and shapes.
fn part_node_matches(c: &Component, n: Ref, shapes: &[Node]) -> bool {
    node_placement(n) == Some(c.placement) && raw_part_name(n) == c.footprint.name && shapes_match(shapes, &raw_part_shapes(n))
}

/// Match the parts that share `uuid` to the footprint nodes that have it by their place and shape.
/// None when any of them has no place and shape of its own to tell it apart, or when identical ones
/// are changed unequally.
pub(super) fn duplicate_parts<'a, 'd>(s: &Sides<'a>, nodes: &[Ref<'d>], uuid: &str, was: &'a Board, now: &'a Board) -> Option<Vec<DupPart<'a, 'd>>> {
    let old: Vec<&'a Component> = was.components.iter().filter(|c| c.origin.as_ref().is_some_and(|o| o.stream.as_str() == uuid)).map(|c| &**c).collect();
    if old.is_empty() || old.len() != nodes.len() {
        return None;
    }
    let mut old_keys = HashSet::new();
    for &c in &old {
        if !old_keys.insert(key(&c.origin)?) {
            return None;
        }
    }
    let now_list: Vec<&'a Component> = now.components.iter().map(|c| &**c).filter(|c| c.origin.as_ref().is_some_and(|o| o.stream.as_str() == uuid)).collect();
    let mut now_keys: HashMap<Key, &'a Component> = HashMap::new();
    for &c in &now_list {
        let k = key(&c.origin)?;
        if !old_keys.contains(&k) || now_keys.insert(k, c).is_some() {
            return None;
        }
    }
    let shapes: Vec<Vec<Node>> = old.iter().map(|c| part::component_shapes(s, c)).collect::<Option<_>>()?;
    let signatures: Vec<String> = shapes.iter().enumerate().map(|(at, shape)| {
        let mut keys: Vec<String> = shape.iter().map(shape_key).collect();
        keys.sort();
        format!("{}|{}", old[at].footprint.name, keys.join("\u{1f}"))
    }).collect();
    let mut groups: Vec<(BoardPlacement, String, Vec<usize>)> = vec![];
    for at in 0..old.len() {
        let place = old[at].placement;
        match groups.iter_mut().find(|(p, k, _)| *p == place && k == &signatures[at]) {
            Some((_, _, group)) => group.push(at),
            None => groups.push((place, signatures[at].clone(), vec![at])),
        }
    }
    let groups: Vec<Vec<usize>> = groups.into_iter().map(|(_, _, group)| group).collect();
    let candidates: Vec<Vec<usize>> = candidate_groups(&groups, nodes.len(), |at, i| part_node_matches(old[at], nodes[i], &shapes[at]))?;
    let mut out = Vec::with_capacity(old.len());
    for (group, candidates) in groups.into_iter().zip(candidates) {
        if group.len() == 1 {
            let old_part = old[group[0]];
            let new = key(&old_part.origin).and_then(|k| now_keys.get(&k).copied());
            out.push(DupPart { node: nodes[candidates[0]], old: old_part, new });
            continue;
        }
        let first = old[group[0]];
        if group.iter().any(|&i| !same_component_besides_id(old[i], first)) {
            return None;
        }
        let mut pairs: Vec<(&'a Component, &'a Component)> = Vec::with_capacity(group.len());
        for &i in &group {
            let old_part = old[i];
            let new_part = key(&old_part.origin).and_then(|k| now_keys.get(&k).copied())?;
            pairs.push((old_part, new_part));
        }
        if pairs.iter().any(|p| !same_component_besides_id(p.1, pairs[0].1)) {
            return None;
        }
        pairs.sort_by_key(|p| key(&p.0.origin).unwrap_or_default());
        for (at, &node_at) in candidates.iter().enumerate() {
            let (old_part, new_part) = pairs[at];
            out.push(DupPart { node: nodes[node_at], old: old_part, new: Some(new_part) });
        }
    }
    Some(out)
}

/// A board as it was read and as it is now.
pub(super) struct Sides<'a> {
    pub was: &'a Board,
    pub now: &'a Board,
    /// The copper layers of each.
    lm: [LayerMap; 2],
    /// KiCad's names of the nets of each.
    names: [Vec<String>; 2],
    /// The locked objects of each.
    locked: [std::collections::HashSet<coppercraft_model::Id>; 2],
    /// The writer's own table of net names, empty as [`ten`] puts in KiCad's.
    pub none: HashMap<String, String>,
}

/// KiCad's names of the nets of `now`, when those of `was` have the `names`.
pub(super) fn named(was: &Board, now: &Board, names: &[String]) -> Vec<String> {
    let known: HashMap<&str, &String> = was.nets.iter().map(|n| n.name.as_str()).zip(names).collect();
    now.nets.iter().map(|n| known.get(n.name.as_str()).map_or(&n.name, |n| *n).clone()).collect()
}

impl<'a> Sides<'a> {
    fn new(was: &'a Board, now: &'a Board, names: &[String]) -> Sides<'a> {
        Sides { was, now, lm: [was, now].map(|b| LayerMap { imported: true, ..LayerMap::new(b) }), names: [names.to_vec(), named(was, now, names)], locked: [was, now].map(Board::locked_ids), none: HashMap::new() }
    }

    pub fn board(&self, now: bool) -> &'a Board {
        if now { self.now } else { self.was }
    }

    pub fn lm(&self, now: bool) -> &LayerMap {
        &self.lm[usize::from(now)]
    }

    pub fn names(&self, now: bool) -> &[String] {
        &self.names[usize::from(now)]
    }

    /// The copper kinds `it` keeps out, when it is a rule area.
    pub fn kept(&self, now: bool, it: &Item, part: Option<Id>) -> Option<Vec<KeptOut>> {
        let Kind::Region { kind, .. } = &it.kind else { return None };
        match kind {
            RegionKind::KeepOut | RegionKind::Cutout => Some(self.lm(now).kept_out(part, it.id, *kind).to_vec()),
            _ => None,
        }
    }

    /// The nodes as KiCad 10 writes them, copper that is drawn with its net.
    pub fn ten(&self, now: bool, it: &Item, nodes: Vec<Node>) -> Vec<Node> {
        let net = it.net.and_then(|n| self.names(now).get(n.0 as usize));
        nodes.into_iter().filter_map(|n| {
            let n = ten(n, self.names(now))?;
            let copper = n.head().is_some_and(|h| h.starts_with("gr_")) && n.find("layer").and_then(|l| l.arg(0)).is_some_and(|l| l.ends_with(".Cu"));
            Some(match net.filter(|_| copper) {
                Some(net) => with(n, node("net").str(net)),
                None => n,
            })
        }).collect()
    }
}

/// What the schematic says of the parts on the board.
pub(super) struct Extra<'a> {
    /// Whether a part is one to fit, as it is now or as it was.
    pub fitted: &'a dyn Fn(bool, &Component) -> bool,
    /// The sheets and symbol of a part that is new on the board.
    pub path: &'a dyn Fn(&Component) -> Option<String>,
    /// The project's named variants, by designator, as read and as they are.
    pub was_variants: &'a [(String, coppercraft_model::Variant)],
    pub variants: &'a [(String, coppercraft_model::Variant)],
}

struct OnBoard<'a> {
    s: &'a Sides<'a>,
    items: [BoardItems<'a>; 2],
}

impl Writer for OnBoard<'_> {
    fn nodes(&self, now: bool, it: &Item) -> Vec<Node> {
        let lm = self.s.lm(now);
        let nodes = drawn(lm, std::slice::from_ref(it)).iter().flat_map(|it| self.items[usize::from(now)].nodes(it, 0, "n")).map(|n| match &it.kind {
            // Said of both sides, as the board's own setting may be another.
            Kind::Via(v) => {
                let side = |name: &str, open: bool| node(name).atom(if open { "no" } else { "yes" });
                with(n, node("tenting").child(side("front", v.mask.open.top)).child(side("back", v.mask.open.bottom)))
            }
            Kind::Pour(p) => exact(n, p),
            Kind::Text(t) => faced(n, t),
            _ => n,
        }).collect();
        let nodes = self.s.ten(now, it, nodes);
        if matches!(it.kind, Kind::Region { kind: RegionKind::Teardrop, .. }) { nodes.iter().map(teardrop).collect() } else { nodes }
    }

    fn links(&self, now: bool, it: &Item) -> (String, Vec<Layer>) {
        let b = self.s.board(now);
        (net_of(b, it), b.stripped_layers(it.id, None).to_vec())
    }

    fn kept(&self, now: bool, it: &Item) -> Option<Vec<KeptOut>> {
        self.s.kept(now, it, None)
    }

    fn locked(&self, now: bool, it: &Item) -> bool {
        self.s.locked[usize::from(now)].contains(&it.id)
    }

    fn point(&self, p: Point) -> (f64, f64) {
        (mm(p.x), -mm(p.y))
    }

    fn delta(&self, d: Point, _: bool) -> (i64, i64) {
        (d.x, -d.y)
    }
}

/// The zone `n` of the pour `p` with the settings our own KiCad files leave out or round.
fn exact(n: Node, p: &Pour) -> Node {
    let n = match p.settings.min_width {
        Some(w) => with(n, node("min_thickness").num(mm(w))),
        None => n,
    };
    let (Some(least), false, Some(fill)) = (p.settings.min_island, p.remove_islands, n.find("fill").cloned()) else { return n };
    let fill = with(fill, node("island_removal_mode").int(2));
    with(n, with(fill, node("island_area_min").num(least as f64 / 1e12)))
}

/// The copper polygon `n` as the zone KiCad has for a teardrop.
fn teardrop(n: &Node) -> Node {
    let of = |name: &str| n.find(name).cloned().into_iter();
    node("zone")
        .children(of("net").chain(of("layer")).chain(of("uuid")))
        .child(node("hatch").atom("edge").num(0.5))
        .child(node("priority").int(30_000))
        .child(node("attr").child(node("teardrop").child(node("type").atom("padvia"))))
        .child(node("connect_pads").atom("yes").child(node("clearance").num(0.0)))
        .child(node("min_thickness").num(0.0254))
        .child(node("fill").atom("yes").child(node("island_removal_mode").int(1)))
        .child(node("polygon").children(of("pts")))
        .child(node("filled_polygon").children(of("layer").chain(of("pts"))))
}

/// The net of an item, which a pad may have in its own field.
pub(super) fn net_of(b: &Board, it: &Item) -> String {
    let own = if let Kind::Pad(p) = &it.kind { p.net } else if let Kind::Pour(p) = &it.kind { p.net } else { None };
    own.or(it.net).and_then(|n| b.net_name(n)).unwrap_or("").to_string()
}

/// The things of ours by the KiCad object they are, and those that are new. A file can have one id
/// for more than one object: as many of ours as `was` has of it are not new.
pub(super) fn known<'a, T: 'a>(was: impl Iterator<Item = &'a T>, now: impl Iterator<Item = &'a T>, origin: impl Fn(&T) -> &Option<Origin>) -> (HashMap<Key, &'a T>, Vec<&'a T>) {
    let mut left: HashMap<Key, usize> = HashMap::new();
    was.filter_map(|t| key(origin(t))).for_each(|k| *left.entry(k).or_default() += 1);
    let (mut twins, mut new) = (HashMap::new(), vec![]);
    for t in now {
        match key(origin(t)).and_then(|k| left.get_mut(&k).filter(|n| **n > 0).map(|n| (k, n))) {
            Some((k, n)) => {
                *n -= 1;
                twins.entry(k).or_insert(t);
            }
            None => new.push(t),
        }
    }
    (twins, new)
}

/// What was done to the items of a board or a part.
pub(super) struct Grouped<'a> {
    /// The pieces of each KiCad object, in order, with what each is now.
    pub of: HashMap<&'a str, Vec<Piece<'a>>>,
    pub new: Vec<&'a Item>,
    /// Items of objects KiCad gives no id, as it does its teardrops, that are not here any more.
    pub gone: Vec<&'a Item>,
}

pub(super) fn grouped<'a>(w: &dyn Writer, was: impl Iterator<Item = &'a Item> + Clone, now: impl Iterator<Item = &'a Item>) -> Grouped<'a> {
    let (twins, mut new) = known(was.clone(), now, |i: &Item| &i.origin);
    // With no id, an object is the one that is just like it.
    let mut gone: Vec<&Item> = was.clone().filter(|i| key(&i.origin).is_none()).collect();
    if !gone.is_empty() {
        new.retain(|i| match gone.iter().position(|g| w.same(g, i)) {
            Some(at) => { gone.remove(at); false }
            None => true,
        });
    }
    let mut out: HashMap<&str, Vec<Piece>> = HashMap::new();
    for i in was {
        if let (Some(k), Some(o)) = (key(&i.origin), &i.origin) {
            out.entry(&o.stream).or_default().push((i, twins.get(&k).copied()));
        }
    }
    Grouped { of: out, new, gone }
}

/// What to do with the objects of the file that share a uuid, by where each starts in it.
fn shared_uuids<'a>(s: &Sides<'a>, w: &OnBoard, root: Ref, was: &'a Board, now: &'a Board, log: &mut Log) -> HashMap<usize, RootPlan<'a>> {
    let root_nodes = nodes_by_uuid(root.lists());
    let mut plans: HashMap<usize, RootPlan<'a>> = HashMap::new();
    for (uuid, nodes) in &root_nodes {
        if nodes.len() < 2 {
            continue;
        }
        let all_parts = nodes.iter().all(|n| n.head() == "footprint");
        let all_items = nodes.iter().all(|n| n.head() != "footprint");
        if all_parts {
            match duplicate_parts(s, nodes, uuid, was, now) {
                Some(parts) => {
                    for p in parts {
                        plans.insert(p.node.range().start, RootPlan::Part(p.old, p.new));
                    }
                }
                None => {
                    if let Some(object) = part_group_change(uuid, was.components.iter().map(|c| &**c), now.components.iter().map(|c| &**c)) {
                        log.refuse(uuid, object);
                    }
                    for n in nodes.iter() {
                        plans.insert(n.range().start, RootPlan::Refuse);
                    }
                }
            }
        } else if all_items {
            match duplicate_items(w, nodes, uuid, was.items.iter().map(|i| &**i), now.items.iter().map(|i| &**i)) {
                Some(items) => {
                    for it in items {
                        plans.insert(it.node.range().start, RootPlan::Item(it.old, it.new));
                    }
                }
                None => {
                    if let Some(object) = item_group_change(uuid, was.items.iter().map(|i| &**i), now.items.iter().map(|i| &**i)) {
                        log.refuse(uuid, object);
                    }
                    for n in nodes.iter() {
                        plans.insert(n.range().start, RootPlan::Refuse);
                    }
                }
            }
        } else {
            if let Some(object) = item_group_change(uuid, was.items.iter().map(|i| &**i), now.items.iter().map(|i| &**i))
                .or_else(|| part_group_change(uuid, was.components.iter().map(|c| &**c), now.components.iter().map(|c| &**c)))
            {
                log.refuse(uuid, object);
            }
            for n in nodes.iter() {
                plans.insert(n.range().start, RootPlan::Refuse);
            }
        }
    }
    plans
}

/// The text of a KiCad board with what differs between `was`, which it was read as, and `now`.
pub(super) fn save<'a>(text: &str, was: &'a Board, now: &'a Board, names: &[String], extra: &Extra, log: &mut Log) -> Result<String, String> {
    let s = Sides::new(was, now, names);
    let doc = Doc::parse(text)?;
    let root = doc.root();
    let twice = duplicate_uuids(root);
    log.uuids.extend(uuids_in(root));
    let removed = [was, now].map(|b| move |id: Id, _: Point, pad: Option<&str>| b.stripped_layers(id, pad).to_vec().into());
    let w = OnBoard { s: &s, items: [BoardItems::new(s.lm(false), was, &s.none, &removed[0]), BoardItems::new(s.lm(true), now, &s.none, &removed[1])] };
    let plans = shared_uuids(&s, &w, root, was, now, log);
    let mut e = Edits::new(&doc);
    let Grouped { of: mut groups, new, gone } = grouped(&w, was.items.iter().map(|i| &**i), now.items.iter().map(|i| &**i));
    let parts: HashMap<String, &Component> = was.components.iter().filter_map(|c| Some((key(&c.origin)?.0, &**c))).collect();
    let (twins, new_parts) = known(was.components.iter().map(|c| &**c), now.components.iter().map(|c| &**c), |c: &Component| &c.origin);
    let mut moved: HashMap<String, Vec<Option<(BoardPlacement, BoardPlacement)>>> = HashMap::new();
    let mut kept: HashMap<String, usize> = HashMap::new();
    for n in root.lists() {
        let Some(uuid) = n.value("uuid") else { continue };
        if let Some(plan) = plans.get(&n.range().start) {
            match *plan {
                RootPlan::Refuse => {}
                RootPlan::Item(old_item, new_item) => object(&mut e, &w, n, &[(old_item, new_item)], log),
                RootPlan::Part(old_part, new_part) => match new_part {
                    Some(new_part) => {
                        let at = {
                            let count = kept.entry(uuid.to_string()).or_default();
                            let at = *count;
                            *count += 1;
                            at
                        };
                        let fitted = ((extra.fitted)(false, old_part), (extra.fitted)(true, new_part));
                        part::edit(&mut e, &s, n, old_part, new_part, fitted, log);
                        if crate::vars::edit_footprint(&mut e, n, (extra.was_variants, &old_part.designator, !fitted.0), (extra.variants, &new_part.designator, !fitted.1)) {
                            log.edited.insert((uuid.to_string(), "variant".into()));
                        }
                        if new_part.placement != old_part.placement {
                            log.moved.insert(uuid.to_string());
                            let spots = moved.entry(uuid.to_string()).or_default();
                            if spots.len() <= at {
                                spots.resize(at + 1, None);
                            }
                            spots[at] = Some((old_part.placement, new_part.placement));
                        }
                    }
                    None => {
                        log.gone.insert(uuid.to_string());
                        e.remove(n);
                    }
                },
            }
            continue;
        }
        if n.head() == "footprint" {
            let Some(c) = parts.get(&*uuid).copied() else { continue };
            match key(&c.origin).and_then(|k| twins.get(&k).copied()) {
                Some(now) => {
                    let fitted = ((extra.fitted)(false, c), (extra.fitted)(true, now));
                    part::edit(&mut e, &s, n, c, now, fitted, log);
                    if crate::vars::edit_footprint(&mut e, n, (extra.was_variants, &c.designator, !fitted.0), (extra.variants, &now.designator, !fitted.1)) {
                        log.edited.insert((uuid.to_string(), "variant".into()));
                    }
                    if now.placement != c.placement {
                        log.moved.insert(uuid.to_string());
                        moved.insert(uuid.to_string(), vec![Some((c.placement, now.placement))]);
                    }
                }
                None => {
                    log.gone.insert(uuid.into_owned());
                    e.remove(n);
                }
            }
        } else if let Some(p) = groups.remove(&*uuid) {
            object(&mut e, &w, n, &p, log);
        }
    }
    teardrops_gone(&mut e, root, &s, &gone, log);
    for it in new {
        for n in w.nodes(true, it) {
            let n = log.named(without(n, &["priority"]), it.id);
            let n = if w.locked(true, it) { with(n, node("locked").atom("yes")) } else { without(n, &["locked"]) };
            e.append(root, &n);
        }
    }
    for c in new_parts {
        let fitted = (extra.fitted)(true, c);
        let vars = crate::vars::board(extra.variants, &c.designator, !fitted);
        let n = part::new(&s, root, c, (extra.path)(c).as_deref(), fitted, log).children(vars);
        e.append(root, &n);
    }
    outline(&mut e, root, &s, log);
    let text = e.apply()?;
    let text = priorities(&text, &s, &twice, log)?;
    let text = part::place(&text, &s, &moved)?;
    let text = groups_kept(&text, log)?;
    if text == doc.text() { Ok(text) } else { layers_listed(&text) }
}

#[derive(Clone, Copy)]
enum RootPlan<'a> {
    Refuse,
    Item(&'a Item, Option<&'a Item>),
    Part(&'a Component, Option<&'a Component>),
}

/// Take out the teardrops that `gone` were, which are found by the corners of their copper.
fn teardrops_gone<'a>(e: &mut Edits<'a>, root: Ref<'a>, s: &Sides, gone: &[&Item], log: &mut Log) {
    let mut at: HashMap<(String, Point), Vec<Ref<'a>>> = HashMap::new();
    for z in root.find_all("zone").filter(|z| !gone.is_empty() && z.value("uuid").is_none() && z.find("attr").is_some_and(|a| a.find("teardrop").is_some())) {
        for f in z.find_all("filled_polygon") {
            let layer = f.value("layer").unwrap_or_default();
            let points = f.find("pts").into_iter().flat_map(|p| p.find_all("xy")).filter_map(|p| Some(Point { x: p.nm(0)?, y: -p.nm(1)? }));
            for p in points {
                at.entry((layer.to_string(), p)).or_default().push(z);
            }
        }
    }
    let mut done = HashSet::new();
    for it in gone {
        let Kind::Region { layer, polygon, kind: RegionKind::Teardrop } = &it.kind else { continue };
        let name = s.lm(false).name(*layer, false);
        // Teardrops that meet share corners: it is the one that has them all.
        let on: Vec<&[Ref]> = polygon.outline.iter().map(|p| at.get(&(name.clone(), *p)).map_or(&[][..], |v| v)).collect();
        let all = |z: &Ref| on.iter().all(|o| o.iter().any(|o| o.range() == z.range()));
        let first = on.first().and_then(|f| f.iter().find(|z| !done.contains(&z.range()) && all(z)));
        if let Some(z) = first {
            done.insert(z.range());
            log.loose.insert(z.raw().into());
            e.remove(*z);
        }
    }
}

/// Take what is gone out of KiCad's groups and tuning patterns, and those that are left with nothing.
fn groups_kept(text: &str, log: &mut Log) -> Result<String, String> {
    let doc = Doc::parse(text)?;
    let present = uuids_in(doc.root());
    let mut e = Edits::new(&doc);
    let lists: Vec<(Ref, Vec<Ref>)> = doc.root().lists().filter(|g| matches!(g.head(), "group" | "generated")).filter_map(|g| Some((g, g.find("members")?.children().skip(1).collect()))).collect();
    // An id that another object still has in the file is not gone.
    let has = |m: &Ref, gone: &HashSet<String>, removed: &HashSet<String>| m.text().is_some_and(|t| (gone.contains(&*t) && !present.contains(&*t)) || removed.contains(&*t));
    // A group can be in another one.
    let mut empty: HashSet<usize> = HashSet::new();
    let mut removed: HashSet<String> = HashSet::new();
    while let Some(i) = (0..lists.len()).find(|i| !empty.contains(i) && !lists[*i].1.is_empty() && lists[*i].1.iter().all(|m| has(m, &log.gone, &removed))) {
        empty.insert(i);
        if let Some(u) = lists[i].0.value("uuid") {
            let u = u.into_owned();
            log.gone.insert(u.clone());
            removed.insert(u);
        }
        e.remove(lists[i].0);
    }
    for (_, (g, members)) in lists.iter().enumerate().filter(|(i, _)| !empty.contains(i)) {
        let gone = members.iter().any(|m| has(m, &log.gone, &removed));
        let changed = members.iter().any(|m| m.text().is_some_and(|t| log.changed.contains(&*t)));
        members.iter().filter(|m| has(m, &log.gone, &removed)).for_each(|m| e.remove(*m));
        if g.head() == "generated" && (gone || changed) {
            let name = g.value("name").unwrap_or_default();
            log.warnings.push(format!("tracks of the tuning pattern \"{name}\" were changed here, and the pattern itself was not: KiCad draws them again its own way when the pattern is edited there; ungroup it in KiCad to keep them as they are"));
        }
    }
    e.apply()
}

/// Every drawing layer that is used has to be in the board's list of layers.
fn layers_listed(text: &str) -> Result<String, String> {
    let doc = Doc::parse(text)?;
    let root = doc.root();
    let Some(table) = root.find("layers") else { return Ok(text.into()) };
    let listed: HashSet<String> = table.lists().map(|l| l.children().nth(1).and_then(Ref::text).unwrap_or_default().into_owned()).collect();
    let mut used: Vec<String> = vec![];
    let mut note = |n: Ref| {
        for l in n.find("layer").into_iter().chain(n.find("layers")).flat_map(|l| l.children().skip(1)).filter_map(|l| l.text()) {
            if !l.contains('*') && !l.contains('&') && l.contains('.') && !listed.contains(&*l) && !used.iter().any(|u| *u == *l) {
                used.push(l.into_owned());
            }
        }
    };
    for n in root.lists().filter(|n| !matches!(n.head(), "layers" | "setup")) {
        note(n);
        if n.head() == "footprint" {
            n.lists().for_each(&mut note);
        }
    }
    let mut e = Edits::new(&doc);
    for name in used {
        let user = || name.strip_prefix("User.").and_then(|n| n.parse::<i64>().ok()).map(|n| 37 + 2 * n);
        let id = FIXED_LAYERS.iter().find(|l| l.1 == name).map(|l| l.0).or_else(user);
        if let Some(id) = id {
            e.append(table, &Node::List(vec![Node::Atom(id.to_string()), Node::Str(name), Node::Atom("user".into())]));
        }
    }
    e.apply()
}

/// Give the zones KiCad priorities that pour them in our order, changing those that do not.
fn priorities(text: &str, s: &Sides, twice: &HashSet<String>, log: &Log) -> Result<String, String> {
    let ranks = |b: &'_ Board| b.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some((i.id, i.origin.clone(), p.order)) } else { None }).collect::<Vec<_>>();
    let (was, now) = (ranks(s.was), ranks(s.now));
    if was.len() == now.len() && was.iter().zip(&now).all(|(a, b)| a.1 == b.1 && a.2 == b.2) {
        return Ok(text.into());
    }
    let doc = Doc::parse(text)?;
    let zones: HashMap<String, Ref> = doc.root().find_all("zone").filter_map(|z| Some((z.value("uuid").filter(|u| !twice.contains(&**u))?.into_owned(), z))).collect();
    // From the last one poured, KiCad's lowest priority, to the first.
    let mut all = now;
    all.sort_by_key(|p| std::cmp::Reverse(p.2));
    let mut e = Edits::new(&doc);
    let old = |z: &Ref| z.value("priority").and_then(|p| p.parse::<i64>().ok()).unwrap_or(0);
    let mut done: HashSet<String> = HashSet::new();
    let (mut last, mut order, mut level) = (-1i64, None, 0i64);
    for (id, origin, rank) in all {
        let uuids = log.placed.get(&(None, id)).cloned().or_else(|| key(&origin).map(|k| vec![k.0])).unwrap_or_default();
        for u in uuids {
            let Some(z) = zones.get(&u).filter(|_| done.insert(u.clone())) else { continue };
            // Pours of one rank here had one priority there.
            if order != Some(rank) {
                (order, level) = (Some(rank), last + 1);
            }
            let has = old(z);
            let need = if has >= level && !log.placed.contains_key(&(None, id)) { has } else { level };
            last = last.max(need);
            if need != has {
                match z.find("priority") {
                    Some(p) => e.replace(p, &node("priority").int(need)),
                    None => e.append(*z, &node("priority").int(need)),
                }
            }
        }
    }
    e.apply()
}

/// The board's own shape: the objects on Edge.Cuts whose edges are all still there stay.
fn outline<'a>(e: &mut Edits<'a>, root: Ref<'a>, s: &Sides, log: &mut Log) {
    let all = |b: &Board| b.outline.iter().chain(b.cutouts.iter().flatten()).cloned().collect::<Vec<_>>();
    let (was, mut now) = (all(s.was), all(s.now));
    if was == now {
        return;
    }
    let known = |x: &Edge, of: &[Edge]| of.iter().position(|o| same_edge(o, x));
    let mut lost: Vec<(Ref<'a>, Vec<Edge>)> = vec![];
    for n in root.lists().filter(|n| n.head().starts_with("gr_") && n.value("layer").as_deref() == Some("Edge.Cuts")) {
        let edges = crate::project::graphic::board_edges(&n.to_node());
        // What is not a line of the board's shape was left out of it when it was read.
        if edges.is_empty() || edges.iter().any(|x| known(x, &was).is_none()) {
            continue;
        }
        if edges.iter().any(|x| known(x, &now).is_none()) {
            lost.push((n, edges));
        } else {
            for x in &edges {
                if let Some(i) = known(x, &now) {
                    now.swap_remove(i);
                }
            }
        }
    }
    // The edges that parts cut are theirs, and stay.
    now.retain(|x| known(x, &was).is_none() || lost.iter().any(|(_, l)| known(x, l).is_some()));
    let width = lost.first().and_then(|(n, _)| n.find("stroke")?.find("width")?.nm(0)).unwrap_or(50_000);
    if let Some(i) = lost.iter().position(|(n, _)| n.head() == "gr_rect" && n.find("radius").is_none())
        && let Some([a, b]) = rectangle(&now)
    {
        let (n, _) = lost.swap_remove(i);
        log.changed.extend(n.value("uuid").map(|u| u.into_owned()));
        for (name, p) in [("start", a), ("end", b)] {
            if let Some(o) = n.find(name) {
                super::merge::set_point(e, o, &node(name).num(mm(p.x)).num(-mm(p.y)));
            }
        }
        now.clear();
    }
    for x in &now {
        let n = crate::pcb::edge_node(x, width, "n");
        // An edge that shares an end with one that is gone is that one, changed.
        let (a, b) = ends(x);
        let twin = lost.iter().position(|(o, l)| match &l[..] {
            [l] => n.head() == Some(o.head()) && [ends(l).0, ends(l).1].iter().any(|p| near(*p, a) || near(*p, b)),
            _ => false,
        });
        let Some(i) = twin else {
            let n = log.anonymous(n);
            e.append(root, &n);
            continue;
        };
        let (old, _) = lost.swap_remove(i);
        log.changed.extend(old.value("uuid").map(|u| u.into_owned()));
        for p in ["start", "mid", "end", "center"] {
            if let (Some(o), Some(v)) = (old.find(p), n.find(p)) {
                super::merge::set_point(e, o, v);
            }
        }
    }
    for (n, _) in lost {
        log.gone.extend(n.value("uuid").map(|u| u.into_owned()));
        e.remove(n);
    }
}

/// Two corners of the rectangle that the lines are, when they are one.
fn rectangle(edges: &[Edge]) -> Option<[Point; 2]> {
    let lines: Vec<(Point, Point)> = edges.iter().filter_map(|e| if let Edge::Line { a, b } = e { Some((*a, *b)) } else { None }).collect();
    if edges.len() != 4 || lines.len() != 4 {
        return None;
    }
    let (lo, hi) = crate::util::bbox_points(lines.iter().flat_map(|l| [l.0, l.1]))?;
    let sides = [(lo, Point { x: hi.x, y: lo.y }), (Point { x: hi.x, y: lo.y }, hi), (hi, Point { x: lo.x, y: hi.y }), (Point { x: lo.x, y: hi.y }, lo)];
    let is = |s: &(Point, Point)| lines.iter().any(|l| l == s || (l.1, l.0) == *s);
    sides.iter().all(is).then_some([Point { x: lo.x, y: hi.y }, Point { x: hi.x, y: lo.y }])
}

/// What a part's footprint is called in the KiCad file: as another part with the same one has it,
/// or by its name alone.
pub(super) fn footprint_name(root: Ref, name: &str) -> String {
    let last = |n: &str| n.rsplit_once(':').map_or(n, |(_, n)| n).to_string();
    root.find_all("footprint").map(|f| f.word(0).into_owned()).find(|n| last(n) == name).unwrap_or_else(|| sanitize(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An arc is the same one when it is read again from the three points it was written with.
    #[test]
    fn a_shallow_arc_is_known_again() {
        let mut far = 0;
        for i in 0..200 {
            let k = f64::from(i);
            let point = |name: &str, x: f64, y: f64| node(name).num((x * 1e6).round() / 1e6).num((y * 1e6).round() / 1e6);
            let n = node("gr_arc").child(point("start", 100.0, 50.0 + k * 0.0137)).child(point("mid", 101.0 + k * 0.0011, 50.05 + k * 0.0073)).child(point("end", 102.0 + k * 0.0023, 50.0));
            let [Edge::Arc { arc }] = crate::project::graphic::board_edges(&n)[..] else { panic!("one arc") };
            let moved = Edge::Arc { arc: coppercraft_model::geom::Arc { centre: Point { x: arc.centre.x + 500_000, y: arc.centre.y + 250_000 }, ..arc } };
            let again = crate::project::graphic::board_edges(&crate::pcb::edge_node(&moved, 50_000, "n"));
            assert!(same_edge(&moved, &again[0]), "{moved:?} {again:?}");
            if let (Edge::Arc { arc: a }, Edge::Arc { arc: b }) = (&moved, &again[0]) {
                far += usize::from(!near(a.centre, b.centre));
            }
        }
        assert!(far > 0, "no centre moved, so this shows nothing");
    }

    /// Zones match by their layers, with one layer written either way and a layer list in any
    /// order; wildcards, stacks and other objects are not equated across the two forms.
    #[test]
    fn zone_layers_are_matched_safely() {
        let same = |a: &str, b: &str| shape_matches(&crate::sexpr::parse(a).unwrap(), &crate::sexpr::parse(b).unwrap());
        for (a, b) in [
            ("(zone (layer \"F.Cu\"))", "(zone (layers \"F.Cu\"))"),
            ("(zone (layers \"F.Cu\"))", "(zone (layer \"F.Cu\"))"),
            ("(zone (layers \"F.Cu\" \"B.Cu\"))", "(zone (layers \"B.Cu\" \"F.Cu\"))"),
        ] {
            assert!(same(a, b), "{a} matches {b}");
        }
        for (a, b) in [
            ("(zone (layer \"F.Cu\"))", "(zone (layers \"B.Cu\"))"),
            ("(zone (layer \"F.Cu\"))", "(zone (layers \"F.Cu\" \"B.Cu\"))"),
            ("(zone (layer \"In1.Cu\"))", "(zone (layers \"In2.Cu\"))"),
            ("(zone (layer \"*.Cu\"))", "(zone (layers \"*.Cu\"))"),
            ("(zone (layer \"F.Cu\"))", "(zone (layers \"*.Cu\"))"),
            ("(zone (layer \"F&B.Cu\"))", "(zone (layers \"F&B.Cu\"))"),
            ("(zone (layer \"F.Cu\"))", "(zone (layers \"F.Cu\" \"F.Cu\"))"),
            ("(zone (layer \"F.Cu\") (layers \"F.Cu\"))", "(zone (layer \"F.Cu\"))"),
            ("(gr_poly (layer \"F.Cu\"))", "(gr_poly (layers \"F.Cu\"))"),
        ] {
            assert!(!same(a, b), "{a} does not match {b}");
        }
    }

    /// A keepout zone whose generated name and single layer are written another way still matches
    /// its raw counterpart, while a non-zone keeps its own name guard.
    #[test]
    fn keepout_zones_match_named_raw_zone() {
        let same = |a: &str, b: &str| shape_matches(&crate::sexpr::parse(a).unwrap(), &crate::sexpr::parse(b).unwrap());
        assert!(same(
            "(zone (layer \"F.Cu\") (name \"keepout\") (keepout (tracks not_allowed)))",
            "(zone (layers \"F.Cu\") (name \"Zone one\") (keepout (tracks not_allowed)))"
        ));
        assert!(!same(
            "(zone (layer \"F.Cu\") (name \"keepout\") (keepout (tracks not_allowed)))",
            "(zone (layers \"F.Cu\") (name \"Zone one\"))"
        ));
        assert!(same(
            "(zone (layer \"F.Cu\") (name \"keepout\") (keepout (tracks not_allowed)))",
            "(zone (layers \"F.Cu\") (name \"keepout\") (keepout (tracks not_allowed)))"
        ));
        assert!(!same(
            "(zone (layer \"F.Cu\") (name \"keepout\"))",
            "(zone (layer \"F.Cu\") (name \"Zone one\"))"
        ));
        assert!(!same(
            "(gr_poly (layer \"F.Cu\") (name \"keepout\"))",
            "(gr_poly (layer \"F.Cu\") (name \"Zone one\"))"
        ));
    }

    /// Region zones match across raw settings our model does not keep, while keepout kind flags
    /// still tell rule areas apart, a pour's own minimum thickness is still compared, and ordinary
    /// pours with different hatch stay distinct.
    #[test]
    fn region_zones_match_across_unkept_raw_settings() {
        let same = |a: &str, b: &str| shape_matches(&crate::sexpr::parse(a).unwrap(), &crate::sexpr::parse(b).unwrap());
        let model = "(zone (layer \"F.Cu\") (name \"keepout\") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.2) (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints not_allowed)) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))";
        let raw = "(zone (layers \"F.Cu\") (name \"Zone one\") (hatch full 0.25) (connect_pads (clearance 0.3)) (min_thickness 0.35) (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))";
        assert!(same(model, raw));
        assert!(!same(model, &raw.replace("(tracks not_allowed)", "(tracks allowed)")));
        assert!(!same(model, &raw.replace("(keepout", "(other")));
        let pour = "(zone (layer \"F.Cu\") (hatch edge 0.5) (min_thickness 0.2) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))";
        assert!(same(pour, &pour.replace("(layer \"F.Cu\")", "(layers \"F.Cu\")")));
        assert!(!same(pour, &pour.replace("(min_thickness 0.2)", "(min_thickness 0.3)")));
        assert!(!same(pour, &pour.replace("(hatch edge 0.5)", "(hatch full 0.25)")));
        let teardrop = "(zone (layer \"F.Cu\") (hatch edge 0.5) (min_thickness 0.0254) (attr (teardrop (type padvia))) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))";
        let raw_tear = "(zone (layer \"F.Cu\") (hatch full 0.25) (min_thickness 0.35) (attr (teardrop (type padvia))) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))";
        assert!(same(teardrop, raw_tear));
        assert!(!same(teardrop, &raw_tear.replace("(attr (teardrop (type padvia)))", "")));
    }

    /// A keepout's permission left out is the default `allowed`, and a permission that differs still
    /// tells two zones apart. Unsupported fields, such as footprints, stay as the raw file has them.
    #[test]
    fn keepout_permissions_match_defaults_and_keep_differences() {
        let same = |a: &str, b: &str| shape_matches(&crate::sexpr::parse(a).unwrap(), &crate::sexpr::parse(b).unwrap());
        for (model, raw) in [
            (
                "(zone (layer \"F.Cu\") (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed)))",
                "(zone (layer \"F.Cu\") (keepout (tracks not_allowed)))",
            ),
            (
                "(zone (layer \"F.Cu\") (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed)))",
                "(zone (layer \"F.Cu\") (keepout (tracks allowed)))",
            ),
            (
                "(zone (layer \"F.Cu\") (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed)))",
                "(zone (layer \"F.Cu\") (keepout))",
            ),
        ] {
            assert!(same(model, raw), "{model} matches {raw}");
        }
        for (model, raw) in [
            (
                "(zone (layer \"F.Cu\") (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed)))",
                "(zone (layer \"F.Cu\") (keepout (tracks allowed)))",
            ),
            (
                "(zone (layer \"F.Cu\") (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed)))",
                "(zone (layer \"F.Cu\") (keepout))",
            ),
            (
                "(zone (layer \"F.Cu\") (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed)))",
                "(zone (layer \"F.Cu\") (keepout (tracks allowed) (vias not_allowed)))",
            ),
            (
                "(zone (layer \"F.Cu\") (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed)))",
                "(zone (layer \"F.Cu\") (keepout (tracks allowed) (pads not_allowed)))",
            ),
        ] {
            assert!(!same(model, raw), "{model} differs from {raw}");
        }
        // Footprints and placement are not in the model, so the raw file keeps their setting.
        assert!(same(
            "(zone (layer \"F.Cu\") (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints not_allowed)))",
            "(zone (layer \"F.Cu\") (keepout (tracks not_allowed) (footprints allowed) (placement (enabled yes))))"
        ));
    }

    /// Unknown permission values, missing or extra tokens, and duplicate fields that disagree are
    /// malformed: do not guess whether they allow or forbid, so they never match a keepout.
    #[test]
    fn keepout_malformed_permissions_do_not_match() {
        let same = |a: &str, b: &str| shape_matches(&crate::sexpr::parse(a).unwrap(), &crate::sexpr::parse(b).unwrap());
        let allowed = "(zone (layer \"F.Cu\") (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed)))";
        let forbids = "(zone (layer \"F.Cu\") (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed)))";
        for malformed in [
            "(zone (layer \"F.Cu\") (keepout (tracks maybe)))",
            "(zone (layer \"F.Cu\") (keepout (tracks)))",
            "(zone (layer \"F.Cu\") (keepout (tracks allowed extra)))",
            "(zone (layer \"F.Cu\") (keepout (tracks allowed) (tracks not_allowed)))",
            "(zone (layer \"F.Cu\") (keepout (tracks not_allowed) (tracks allowed)))",
        ] {
            assert!(!same(allowed, malformed), "{allowed} differs from {malformed}");
            assert!(!same(forbids, malformed), "{forbids} differs from {malformed}");
        }
        assert!(!same(
            "(zone (layer \"F.Cu\") (keepout (tracks maybe)))",
            "(zone (layer \"F.Cu\") (keepout (tracks maybe)))"
        ));
        // Repeated fields that agree with each other keep their clear meaning.
        assert!(same(
            allowed,
            "(zone (layer \"F.Cu\") (keepout (tracks allowed) (tracks allowed)))"
        ));
    }

    /// Fill polygons match when their one ring is the same from another corner or direction, and
    /// empty, short, repeated or malformed rings never match.
    #[test]
    fn filled_polygon_rings_match_by_shape_and_reject_malformed() {
        let same = |a: &str, b: &str| {
            let (a, b) = (crate::sexpr::parse(a).unwrap(), crate::sexpr::parse(b).unwrap());
            filled_polygon_matches(&a, &b, false) && filled_polygon_matches(&a, &b, true)
        };
        let fill = |pts: &str| format!("(filled_polygon (layer \"F.Cu\") {pts})");
        let ring = |pts: &str| format!("(pts {pts})");
        let base = ring("(xy 0 0) (xy 1 0) (xy 1 1) (xy 0 1)");
        assert!(same(&fill(&base), &fill(&base)));
        assert!(same(&fill(&base), &fill(&ring("(xy 1 0) (xy 1 1) (xy 0 1) (xy 0 0)"))), "rotated");
        assert!(same(&fill(&base), &fill(&ring("(xy 0 0) (xy 0 1) (xy 1 1) (xy 1 0)"))), "reversed");
        assert!(same(&fill(&base), &fill(&ring("(xy 1 1) (xy 1 0) (xy 0 0) (xy 0 1)"))), "rotated and reversed");
        assert!(!same(&fill(&base), &fill(&ring("(xy 0 0) (xy 1 0) (xy 0 1) (xy 1 1)"))), "a different order");
        for malformed in [
            "(pts)".to_string(),
            "(pts (xy 0 0))".to_string(),
            "(pts (xy 0 0) (xy 1 0))".to_string(),
            format!("{base} {base}"),
            format!("{base} {}", ring("(xy 2 2) (xy 3 2) (xy 3 3)")),
            "(pts (xy 0 0) (xy 1 0) (arc 1 1))".to_string(),
        ] {
            assert!(!same(&fill(&malformed), &fill(&malformed)), "malformed ring {malformed} never matches");
        }
        assert!(!same(&fill(&base), "(filled_polygon (layer \"F.Cu\"))"), "a missing ring never matches");
    }

    #[test]
    fn canonical_rings_handle_periodic_corners_and_empty_rings() {
        let ring = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let square = ring(&["a", "b", "c", "d"]);
        assert!(same_ring(&square, &ring(&["c", "d", "a", "b"])));
        assert!(same_ring(&square, &ring(&["a", "d", "c", "b"])));
        assert!(!same_ring(&square, &ring(&["a", "b", "d", "c"])));
        let repeated = ring(&["a", "b", "a", "b"]);
        assert!(same_ring(&repeated, &ring(&["b", "a", "b", "a"])));
        assert!(!same_ring(&[], &[]));
    }

    /// Duplicate pours match fill rings from another corner or direction across raw hatch, while
    /// ordinary shape matching still compares hatch.
    #[test]
    fn duplicate_pour_matching_uses_canonical_fill_rings() {
        let zone = |pts: &str, hatch: &str| {
            crate::sexpr::parse(&format!(
                "(zone (layer \"F.Cu\") (hatch {hatch}) (min_thickness 0.2) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))) (filled_polygon (layer \"F.Cu\") (pts {pts})))"
            )).unwrap()
        };
        let model = zone("(xy 0 0) (xy 1 0) (xy 1 1) (xy 0 1)", "edge 0.5");
        let raw = zone("(xy 1 1) (xy 0 1) (xy 0 0) (xy 1 0)", "full 0.25");
        assert!(shape_matches_with(&model, &raw, true), "duplicate pour fill rings match across raw hatch");
        assert!(!shape_matches_with(&model, &raw, false), "ordinary shape matching still compares hatch");
    }
}
