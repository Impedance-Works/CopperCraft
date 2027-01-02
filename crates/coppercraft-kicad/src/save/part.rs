//! Edits of a part on the board, written into its KiCad footprint.

use super::board::{Grouped, Sides, duplicate_items, grouped, item_group_change, net_of, nodes_by_uuid};
use super::item::{Log, Writer, faced, object};
use super::merge::{identified, merge, place as place_at, points, points_but, ten, with, without};
use crate::import::model_or_why_board;
use crate::models::{Written, model_node};
use crate::pcb::{Frame, Nets, component_node, field, footprint_items};
use crate::sexpr::{Doc, Edits, Node, Ref, node};
use crate::ties::{TIED, tied};
use crate::util::norm_angle;
use coppercraft_model::geom::{BoardPlacement, Point};
use coppercraft_model::pcb::{COMPONENT_KIND, Component, Item, KeptOut, Kind, Layer, PICK_AND_PLACE, Pad};
use coppercraft_model::{Id, Param};
use coppercraft_model::sch::PartType;
use std::collections::{HashMap, HashSet};

/// A bare hole with no copper round it.
fn ringless(p: &Pad) -> bool {
    p.hole.as_ref().is_some_and(|h| !h.plated && p.size.x <= h.slot.unwrap_or(h.diameter) && p.size.y <= h.diameter)
}

/// The pad `n` without its copper layers, where it has others. KiCad may have a hole with no ring on
/// the mask alone, so the layers have to be told again when the hole gets a ring.
fn uncoppered(n: Node) -> Node {
    let Some(Node::List(v)) = n.find("layers") else { return n };
    let rest: Vec<Node> = v.iter().filter(|l| !l.text().is_some_and(|l| l.ends_with(".Cu"))).cloned().collect();
    if rest.len() < 2 { n } else { with(n, Node::List(rest)) }
}

/// The items of a part, both as it was and as it is now where the part was.
struct OnPart<'a> {
    s: &'a Sides<'a>,
    parts: [&'a Component; 2],
    place: BoardPlacement,
}

impl Writer for OnPart<'_> {
    fn nodes(&self, now: bool, it: &Item) -> Vec<Node> {
        let (b, c) = (self.s.board(now), self.parts[usize::from(now)]);
        let frame = Frame::placed(self.place.xf());
        let (nodes, _) = footprint_items(self.s.lm(now), &frame, Some(c), Some(&Nets { board: b, names: &self.s.none }), std::slice::from_ref(it), "n", &|p| b.stripped_layers(c.id, Some(&p.name)).to_vec().into());
        let nodes = self.s.ten(now, it, nodes);
        match &it.kind {
            Kind::Text(t) => nodes.into_iter().map(|n| faced(n, t)).collect(),
            Kind::Pad(p) if ringless(p) => nodes.into_iter().map(uncoppered).collect(),
            _ => nodes,
        }
    }

    fn links(&self, now: bool, it: &Item) -> (String, Vec<Layer>) {
        let (b, c) = (self.s.board(now), self.parts[usize::from(now)]);
        let removed = if let Kind::Pad(p) = &it.kind { b.stripped_layers(c.id, Some(&p.name)) } else { &[] };
        (net_of(b, it), removed.to_vec())
    }

    fn kept(&self, now: bool, it: &Item) -> Option<Vec<KeptOut>> {
        self.s.kept(now, it, Some(self.parts[usize::from(now)].id))
    }

    fn point(&self, p: Point) -> (f64, f64) {
        Frame::placed(self.place.xf()).pt(p)
    }

    fn delta(&self, d: Point, zone: bool) -> (i64, i64) {
        if zone {
            let xf = self.place.xf();
            let d = xf.apply(d) - xf.apply(Point::ZERO);
            return (d.x, -d.y);
        }
        (d.x, if self.place.mirror { d.y } else { -d.y })
    }
}

/// The field `name` of a footprint.
fn property<'a>(old: Ref<'a>, name: &str) -> Option<Ref<'a>> {
    old.find_all("property").find(|p| p.word(0) == name)
}

/// Set the second word of a field.
fn say<'a>(e: &mut Edits<'a>, p: Ref<'a>, value: &str, log: &mut Log) {
    log.changed.extend(p.value("uuid").map(|u| u.into_owned()));
    if let Some(v) = p.arg(1).filter(|_| p.word(1) != value) {
        e.replace(v, &Node::Str(value.into()));
    }
}

/// Whether the parameter `name` is a word of the footprint's `(attr ..)`, not a field.
fn worded_param(name: &str) -> bool {
    matches!(name, COMPONENT_KIND | PICK_AND_PLACE)
}

fn params<'a>(e: &mut Edits<'a>, old: Ref<'a>, was: &[Param], now: &[Param], fab: &str, log: &mut Log, seed: &str) {
    let of = |all: &[Param], name: &str| all.iter().find(|p| p.name == name).map(|p| p.value.clone());
    let mut names: Vec<&str> = was.iter().chain(now).map(|p| p.name.as_str()).filter(|n| !worded_param(n)).collect();
    let mut seen = HashSet::new();
    names.retain(|n| seen.insert(*n));
    for name in names {
        let (a, b) = (of(was, name), of(now, name));
        if a == b {
            continue;
        }
        let empty = b.as_ref().is_none_or(String::is_empty);
        match (property(old, name), b) {
            // KiCad gives every footprint these.
            (Some(p), _) if empty && !matches!(name, "Value" | "Datasheet" | "Description") => {
                if let Some(u) = p.value("uuid") {
                    log.gone.insert(u.into_owned());
                }
                e.remove(p);
            }
            (Some(p), b) => say(e, p, &b.unwrap_or_default(), log),
            (None, Some(b)) if !empty => {
                let u = (0..).map(|k| crate::util::uuid(&format!("{seed}/{name}/{k}"))).find(|u| !log.uuids.contains(u)).unwrap_or_default();
                log.uuids.insert(u.clone());
                let n = identified(field(name, &b, fab, true, "n", false), &u);
                match old.find_all("property").last() {
                    Some(p) => e.insert_after(p, &n),
                    None => e.append(old, &n),
                }
            }
            _ => {}
        }
    }
}

/// The 3D models of a part that are files. One that is embedded here has no file to name.
fn model_nodes(c: &Component) -> Vec<Node> {
    c.footprint.bodies.iter().filter(|b| b.model.is_none() && b.has_model()).map(|b| model_node(&b.file, &b.model_place())).collect()
}

/// Write what was done to a part's 3D models. Those the import leaves out stay as they are.
fn models<'a>(e: &mut Edits<'a>, old: Ref<'a>, was: &Component, now: &Component) {
    let (was, mut new) = (model_nodes(was), model_nodes(now));
    if was == new {
        return;
    }
    let there = old.find_all("model").filter(|m| matches!(model_or_why_board(&m.to_node()), Ok(Some(_))));
    let mut other = vec![];
    for (at, was) in there.zip(&was) {
        match new.iter().position(|n| n == was) {
            Some(i) => drop(new.remove(i)),
            None => other.push((at, was)),
        }
    }
    let mut new = new.into_iter();
    for (at, was) in other {
        match new.next() {
            Some(n) => merge(e, at, was, &n),
            None => e.remove(at),
        }
    }
    new.for_each(|n| e.append(old, &n));
}

/// Put `(name yes)` on, or take it off.
fn flag<'a>(e: &mut Edits<'a>, old: Ref<'a>, name: &str, on: bool) {
    match old.find(name) {
        Some(n) if on => e.replace(n, &node(name).atom("yes")),
        Some(n) => e.remove(n),
        None if on => e.append(old, &node(name).atom("yes")),
        None => {}
    }
}

/// Write what was done to a part, but not to its place, into the footprint `old`. `fitted` says
/// whether it is one to fit, as it was and as it is.
pub(super) fn edit<'a, 'b>(e: &mut Edits<'a>, s: &Sides, old: Ref<'a>, was: &'b Component, now: &'b Component, fitted: (bool, bool), log: &mut Log) {
    let fab = if was.placement.mirror { "B.Fab" } else { "F.Fab" };
    let own = old.value("uuid").unwrap_or_default().into_owned();
    let edits = [("locked", was.locked != now.locked), ("descr", was.footprint.description != now.footprint.description), ("name", was.footprint.name != now.footprint.name), ("model", was.footprint.bodies != now.footprint.bodies)];
    if was.designator != now.designator {
        let own = old.find_all("fp_text").find(|t| t.word(0) == "reference");
        if let Some(p) = property(old, "Reference").or(own) {
            say(e, p, &now.designator, log);
        }
    }
    params(e, old, &was.params, &now.params, fab, log, &format!("coppercraft/{}", now.id.0));
    if was.locked != now.locked {
        flag(e, old, "locked", now.locked);
    }
    if was.footprint.description != now.footprint.description {
        match old.find("descr") {
            Some(d) => e.replace(d, &node("descr").str(&now.footprint.description)),
            None => e.append(old, &node("descr").str(&now.footprint.description)),
        }
    }
    if was.footprint.name != now.footprint.name
        && let Some(name) = old.arg(0)
    {
        let nick = old.word(0).rsplit_once(':').map(|(n, _)| format!("{n}:")).unwrap_or_default();
        e.replace(name, &Node::Str(format!("{nick}{}", now.footprint.name)));
    }
    let kinds = (was.kind().unwrap_or_default(), now.kind().unwrap_or_default());
    let mut words = if kinds.0 != kinds.1 { type_words(kinds.1).to_vec() } else { vec![] };
    if fitted.0 != fitted.1 {
        words.push(("dnp", !fitted.1));
    }
    if was.in_pick_and_place() != now.in_pick_and_place() {
        words.push(("exclude_from_pos_files", !now.in_pick_and_place()));
    }
    log.edited.extend(edits.iter().filter(|w| w.1).chain(&words).map(|w| (own.clone(), w.0.to_string())));
    models(e, old, was, now);
    attrs(e, old, &words);
    if retie(e, old, was, now) {
        log.edited.insert((own.clone(), TIED.into()));
    }
    let w = OnPart { s, parts: [was, now], place: was.placement };
    log.within = Some(now.id);
    let Grouped { of: mut groups, new, .. } = grouped(&w, was.footprint.items.iter(), now.footprint.items.iter());
    let nodes = nodes_by_uuid(old.lists());
    let mut plans: HashMap<usize, Option<(&Item, Option<&Item>)>> = HashMap::new();
    for (uuid, list) in &nodes {
        if list.len() < 2 {
            continue;
        }
        match duplicate_items(&w, list, uuid, was.footprint.items.iter(), now.footprint.items.iter()) {
            Some(items) => {
                for it in items {
                    plans.insert(it.node.range().start, Some((it.old, it.new)));
                }
            }
            None => {
                if let Some(object) = item_group_change(uuid, was.footprint.items.iter(), now.footprint.items.iter()) {
                    log.refuse(uuid, object);
                }
                for n in list.iter() {
                    plans.insert(n.range().start, None);
                }
            }
        }
    }
    for n in old.lists() {
        if let Some(&plan) = plans.get(&n.range().start) {
            if let Some((old_item, new_item)) = plan {
                object(e, &w, n, &[(old_item, new_item)], log);
            }
            continue;
        }
        let Some(uuid) = n.value("uuid") else { continue };
        if let Some(p) = groups.remove(&*uuid) {
            object(e, &w, n, &p, log);
        }
    }
    for it in new {
        let nodes = w.nodes(true, it);
        if let ([n], Some(p)) = (&nodes[..], shown_field(old, it)) {
            show(e, p, n);
            log.changed.extend(p.value("uuid").map(|u| u.into_owned()));
            log.place(it.id, p.value("uuid").unwrap_or_default().into_owned());
            continue;
        }
        for n in nodes {
            let n = log.named(n, it.id);
            e.append(old, &n);
        }
    }
    log.within = None;
}

/// The hidden field that a new text of a part shows.
fn shown_field<'a>(old: Ref<'a>, it: &Item) -> Option<Ref<'a>> {
    let Kind::Text(t) = &it.kind else { return None };
    let name = match t.text.as_str() {
        ".Designator" => "Reference",
        ".Comment" => "Value",
        _ => return None,
    };
    property(old, name).filter(|p| p.find("hide").is_some())
}

/// Show the field `p` where and as the text `n` is.
fn show<'a>(e: &mut Edits<'a>, p: Ref<'a>, n: &Node) {
    let Node::List(kept) = without(p.to_node(), &["at", "layer", "hide", "unlocked", "effects"]) else { return };
    let look = ["at", "unlocked", "layer", "effects"].iter().filter_map(|c| n.find(c).cloned());
    e.replace(p, &Node::List(kept.into_iter().chain(look).collect()));
}

/// The words of `(attr ..)` that say what type a part is, and whether they are there.
fn type_words(kind: PartType) -> [(&'static str, bool); 2] {
    [("exclude_from_bom", !kind.in_bom()), ("board_only", !kind.on_board())]
}

/// Put words in the part's `(attr ..)`, or take them out.
fn attrs<'a>(e: &mut Edits<'a>, old: Ref<'a>, words: &[(&str, bool)]) {
    let had = old.find("attr").map(Ref::to_node);
    let new = worded(had.clone().unwrap_or(node("attr")), words);
    let empty = matches!(&new, Node::List(v) if v.len() < 2);
    match old.find("attr") {
        Some(a) if empty => e.remove(a),
        Some(a) if had.as_ref() != Some(&new) => e.replace(a, &new),
        None if !empty => e.append(old, &new),
        _ => {}
    }
}

fn worded(attr: Node, words: &[(&str, bool)]) -> Node {
    let Node::List(mut v) = attr else { return attr };
    for (word, on) in words {
        let has = v.iter().skip(1).any(|c| c.text() == Some(word));
        if *on && !has {
            v.push(Node::Atom((*word).into()));
        } else if !on {
            v.retain(|c| c.text() != Some(word));
        }
    }
    Node::List(v)
}

/// Write which pads a part joins, when it became a net tie or is none any more, or its pads have other names.
fn retie<'a>(e: &mut Edits<'a>, old: Ref<'a>, was: &Component, now: &Component) -> bool {
    let name = |i: &Item| if let Kind::Pad(p) = &i.kind { Some(p.name.clone()) } else { None };
    let names: HashMap<Id, String> = now.footprint.items.iter().filter_map(|i| Some((i.id, name(i)?))).collect();
    let other: HashMap<String, String> = was.footprint.items.iter().filter_map(|i| Some((name(i)?, names.get(&i.id)?.clone()))).filter(|(a, b)| a != b).collect();
    match (old.find(TIED), tied(Some(old), now, &|p| other.get(p).cloned().unwrap_or_else(|| p.into()))) {
        (Some(g), None) => e.remove(g),
        (Some(g), Some(n)) if !other.is_empty() => e.replace(g, &n),
        (None, Some(n)) => e.append(old, &n),
        _ => return false,
    }
    true
}

/// A part that KiCad did not have.
pub(super) fn new(s: &Sides, root: Ref, c: &Component, path: Option<&str>, fitted: bool, log: &mut Log) -> Node {
    let b = s.now;
    let n = component_node(s.lm(true), &Nets { board: b, names: &s.none }, c, "", "", path, "n", &|id, _, pad| b.stripped_layers(id, pad).to_vec().into(), &Written::default());
    let mut n = ten(n, s.names(true)).unwrap_or(node("footprint"));
    let known = ["Value", "Datasheet", "Description"];
    let fab = if c.placement.mirror { "B.Fab" } else { "F.Fab" };
    if let Node::List(v) = &mut n {
        if !c.footprint.bodies.iter().any(|b| b.has_model()) {
            // Our own KiCad files give a standard chip KiCad's model.
            v.retain(|f| f.head() != Some("model"));
        }
        v[1] = Node::Str(super::board::footprint_name(root, &c.footprint.name));
        for p in c.params.iter().filter(|p| !worded_param(&p.name) && !p.value.is_empty()) {
            let old = v.iter_mut().find(|f| f.head() == Some("property") && f.arg(0) == Some(&p.name)).filter(|_| known.contains(&p.name.as_str()));
            match old {
                Some(Node::List(f)) => f[2] = Node::Str(p.value.clone()),
                _ => {
                    let at = v.iter().rposition(|f| f.head() == Some("property")).map_or(v.len(), |i| i + 1);
                    v.insert(at, field(&p.name, &p.value, fab, true, "n", false));
                }
            }
        }
        // The Value is a field the footprint's own text shows, where it has one.
        v.iter_mut().filter(|f| f.head() == Some("property") && f.arg(0) == Some("Value")).for_each(|f| {
            if let Node::List(f) = f && !f.iter().any(|c| c.head() == Some("hide")) {
                f.push(node("hide").atom("yes"));
            }
        });
        let words = [&type_words(c.kind().unwrap_or_default())[..], &[("dnp", !fitted)]].concat();
        v.iter_mut().filter(|a| a.head() == Some("attr")).for_each(|a| *a = worded(a.clone(), &words));
        if c.is_net_tie() {
            // A copy joins the pads that the part it was copied from joins.
            let same = |f: &Ref| f.find(TIED).is_some() && f.word(0).rsplit(':').next() == Some(&*c.footprint.name);
            let from = c.origin.as_ref().and_then(|o| root.find_all("footprint").find(|f| f.value("uuid").as_deref() == Some(&*o.stream)));
            if let Some(from) = from.filter(|f| f.find(TIED).is_some()).or_else(|| root.find_all("footprint").find(same)) {
                v.retain(|f| f.head() != Some(TIED));
                v.extend(tied(Some(from), c, &|p| p.into()));
            }
        }
        // Each thing in it gets an id of its own; `placed` takes those of the items, in order.
        let nodes = |i: &Item| footprint_items(s.lm(true), &Frame::placed(c.placement.xf()), Some(c), None, std::slice::from_ref(i), "n", &|_| Default::default()).0.len();
        log.within = Some(c.id);
        let mut ids = c.footprint.items.iter().flat_map(|i| std::iter::repeat_n(i, nodes(i)));
        for f in v.iter_mut() {
            let ours = f.head() == Some("property");
            if f.find("uuid").is_some() {
                let it = if ours { None } else { ids.next() };
                let n = match it.map(|i| &i.kind) {
                    Some(Kind::Text(t)) => faced(f.clone(), t),
                    _ => f.clone(),
                };
                *f = match it {
                    Some(i) => log.named(n, i.id),
                    None => log.anonymous(n),
                };
            }
        }
        log.within = None;
    }
    log.named(n, c.id)
}

/// What a part draws, without its fields and name, for telling two parts of one KiCad id apart.
pub(super) fn component_shapes(s: &Sides, c: &Component) -> Option<Vec<Node>> {
    let w = OnPart { s, parts: [c, c], place: c.placement };
    let mut out = Vec::new();
    for it in &c.footprint.items {
        if matches!(it.kind, Kind::Text(_)) {
            continue;
        }
        let nodes = w.nodes(false, it);
        if nodes.is_empty() {
            return None;
        }
        out.extend(nodes);
    }
    Some(out)
}

/// Move the parts in `moved` to where they are now. Each place is the how manieth footprint with
/// that KiCad id that is left, so two parts that share one id keep their places apart.
pub(super) fn place(text: &str, s: &Sides, moved: &HashMap<String, Vec<Option<(BoardPlacement, BoardPlacement)>>>) -> Result<String, String> {
    if moved.is_empty() {
        return Ok(text.into());
    }
    let doc = Doc::parse(text)?;
    let mut e = Edits::new(&doc);
    let mut seen: HashMap<String, usize> = HashMap::new();
    for n in doc.root().find_all("footprint") {
        let Some(u) = n.value("uuid") else { continue };
        let at = {
            let count = seen.entry(u.to_string()).or_default();
            let at = *count;
            *count += 1;
            at
        };
        if let Some((was, now)) = moved.get(&*u).and_then(|v| v.get(at)).copied().flatten() {
            move_part(&mut e, s, n, was, now)?;
        }
    }
    let text = e.apply()?;
    let doc = Doc::parse(&text)?;
    let mut e = Edits::new(&doc);
    let mut seen: HashMap<String, usize> = HashMap::new();
    for n in doc.root().find_all("footprint") {
        let Some(u) = n.value("uuid") else { continue };
        let at = {
            let count = seen.entry(u.to_string()).or_default();
            let at = *count;
            *count += 1;
            at
        };
        if let Some((was, now)) = moved.get(&*u).and_then(|v| v.get(at)).copied().flatten()
            && was.mirror != now.mirror
        {
            n.find_all("pad").for_each(|p| layers_swapped(&mut e, s, p));
        }
    }
    e.apply()
}

/// What a pad and each layer of its padstack say of a shape.
const SHAPE: [&str; 12] = ["size", "rect_delta", "roundrect_rratio", "chamfer_ratio", "chamfer", "thermal_gap", "thermal_bridge_width", "thermal_bridge_angle", "zone_connect", "clearance", "options", "primitives"];

/// Turn the padstack of a pad over: what the front had goes to the back, and the other way round. The
/// pad itself has the front's.
fn layers_swapped<'a>(e: &mut Edits<'a>, s: &Sides, pad: Ref<'a>) {
    let Some(stack) = pad.find("padstack") else { return };
    let copper: Vec<&str> = s.lm(false).copper.iter().map(|c| c.1.as_str()).collect();
    for l in stack.find_all("layer") {
        let (Some(name), Some(i)) = (l.arg(0), copper.iter().position(|c| *c == l.word(0))) else { continue };
        if i > 0 && i + 1 < copper.len() {
            e.replace(name, &Node::Str(copper[copper.len() - 1 - i].into()));
        }
    }
    let Some(back) = stack.find_all("layer").find(|l| l.word(0) == "B.Cu") else { return };
    if let (Some(a), Some(b)) = (pad.arg(2), back.find("shape").and_then(|s| s.arg(0))) {
        let (front, rear) = (a.to_node(), b.to_node());
        e.replace(a, &rear);
        e.replace(b, &front);
    }
    for name in SHAPE {
        match (pad.find(name), back.find(name)) {
            (Some(a), Some(b)) => {
                e.replace(a, &b.to_node());
                e.replace(b, &a.to_node());
            }
            (Some(from), None) => { e.append(back, &from.to_node()); e.remove(from); }
            (None, Some(from)) => { e.append(pad, &from.to_node()); e.remove(from); }
            (None, None) => {}
        }
    }
    // The pad has the offset of its shape with its hole.
    let hole = pad.find("drill");
    match (hole.and_then(|d| d.find("offset")), back.find("offset")) {
        (Some(a), Some(b)) => {
            e.replace(a, &b.to_node());
            e.replace(b, &a.to_node());
        }
        (Some(a), None) => { e.append(back, &a.to_node()); e.remove(a); }
        (None, Some(b)) => {
            match hole {
                Some(h) => e.append(h, &b.to_node()),
                None => e.append(pad, &node("drill").child(b.to_node())),
            }
            e.remove(b);
        }
        (None, None) => {}
    }
}

/// The way a barcode at `angle` reads once its part is moved. KiCad keeps it in board coordinates,
/// and draws one on a back layer mirrored before it turns it.
/// `moved` is where a point of the board goes with the part.
fn barcode_angle(angle: f64, back: bool, flip: bool, moved: &dyn Fn(Point) -> Point) -> f64 {
    let sign = |back| if back { -1.0 } else { 1.0 };
    let (sin, cos) = angle.to_radians().sin_cos();
    let along = Point { x: (cos * sign(back) * 1e9).round() as i64, y: (sin * sign(back) * 1e9).round() as i64 };
    let d = moved(along) - moved(Point::ZERO);
    let turned = (d.y as f64 * sign(back != flip)).atan2(d.x as f64 * sign(back != flip)).to_degrees();
    norm_angle((turned * 1e4).round() / 1e4)
}

/// Move a dimension in a part. KiCad keeps its points on the board, and says of a horizontal or
/// vertical one how far its line is from the first end, along one axis.
fn move_dimension<'a>(e: &mut Edits<'a>, c: Ref<'a>, flip: bool, turn: &dyn Fn(f64) -> f64, on_board: &dyn Fn((i64, i64)) -> (i64, i64)) -> Result<(), String> {
    let kind = c.value("type").unwrap_or_default();
    let height = c.find("height").and_then(|h| h.arg(0).zip(h.nm(0)));
    let orientation = c.find("orientation").and_then(|o| o.arg(0));
    match (&*kind, height) {
        ("aligned", Some((word, h))) if flip => e.replace(word, &super::merge::length(-h)),
        ("orthogonal", Some((word, h))) => {
            let across = if orientation.is_some_and(|o| o.raw() == "1") { (h, 0) } else { (0, h) };
            let (from, to) = (on_board((0, 0)), on_board(across));
            let (x, y) = (to.0 - from.0, to.1 - from.1);
            if x.abs() > 1 && y.abs() > 1 {
                return Err("a part with a horizontal or vertical KiCad dimension can only be turned by quarter turns: turn it by 90 degrees, or delete the dimension".into());
            }
            let upright = x.abs() > y.abs();
            let new = if upright { x } else { y };
            if new != h {
                e.replace(word, &super::merge::length(new));
            }
            let axis = Node::Atom(if upright { "1" } else { "0" }.into());
            match orientation {
                Some(o) if o.raw() != if upright { "1" } else { "0" } => e.replace(o, &axis),
                None if upright => e.append(c, &node("orientation").child(axis)),
                _ => {}
            }
        }
        _ => {}
    }
    if let Some(ends) = c.find("pts") {
        points(e, ends, on_board);
    }
    if let Some(text) = c.find("gr_text") {
        if let Some(at) = text.find("at") {
            let to = on_board((at.nm(0).unwrap_or(0), at.nm(1).unwrap_or(0)));
            place_at(e, at, to, turn(at.num(2).unwrap_or(0.0)));
        }
        if let Some(letters) = text.find("render_cache") {
            points(e, letters, on_board);
        }
        justified(e, text, flip, false);
    }
    Ok(())
}

fn move_part<'a>(e: &mut Edits<'a>, s: &Sides, n: Ref<'a>, was: BoardPlacement, now: BoardPlacement) -> Result<(), String> {
    let flip = was.mirror != now.mirror;
    let turn = |a: f64| {
        let own = if was.mirror { was.rotation - a } else { a - was.rotation };
        norm_angle(if now.mirror { now.rotation - own } else { own + now.rotation })
    };
    if let Some(at) = n.find("at") {
        place_at(e, at, (now.at.x, -now.at.y), norm_angle(now.rotation));
    }
    let across = |(x, y): (i64, i64)| (x, if flip { -y } else { y });
    let (a, b) = (was.xf(), now.xf());
    let on_board = |(x, y): (i64, i64)| {
        let p = b.apply(a.unapply(Point { x, y: -y }));
        (p.x, -p.y)
    };
    for c in n.lists() {
        match c.head() {
            "zone" => points(e, c, &on_board),
            "barcode" => {
                if let Some(at) = c.find("at") {
                    let back = c.value("layer").is_some_and(|l| l.starts_with("B."));
                    let to = on_board((at.nm(0).unwrap_or(0), at.nm(1).unwrap_or(0)));
                    place_at(e, at, to, barcode_angle(at.num(2).unwrap_or(0.0), back, flip, &|p| b.apply(a.unapply(p))));
                }
            }
            "dimension" => move_dimension(e, c, flip, &turn, &on_board)?,
            "pad" | "property" | "fp_text" => {
                let mut across_the_point = false;
                if let Some(at) = c.find("at") {
                    let (x, y) = across((at.nm(0).unwrap_or(0), at.nm(1).unwrap_or(0)));
                    let angle = at.num(2).unwrap_or(0.0);
                    place_at(e, at, (x, y), turn(angle));
                    // KiCad turns such a text about its point to keep it readable, and ours turns in
                    // its place. The other side is seen top to bottom, so a text there is half a turn on.
                    let reads = |a: f64| if !c.flag("unlocked") && (90.001..=270.001).contains(&norm_angle(a)) { a + 180.0 } else { a };
                    let ours = turn(reads(angle)) + if flip { 180.0 } else { 0.0 };
                    if c.head() != "pad" && (norm_angle(reads(turn(angle)) - ours) - 180.0).abs() < 0.01 {
                        across_the_point = true;
                    }
                }
                justified(e, c, flip, across_the_point);
                if flip {
                    c.find("padstack").into_iter().flat_map(|p| p.find_all("layer")).chain([c]).for_each(|l| mirrored(e, l));
                }
            }
            h if flip && h.starts_with("fp_") => points_but(e, c, "render_cache", &across),
            _ => {}
        }
        if let Some(letters) = c.find("render_cache") {
            // The shapes of the letters, which are where they are on the board.
            points(e, letters, &on_board);
        }
        if flip {
            let within = c.find_all("filled_polygon").chain(c.find_all("gr_text")).filter_map(|f| f.find("layer"));
            c.find("layer").into_iter().chain(c.find("layers")).chain(within).for_each(|l| other_side(e, s, l));
        }
    }
    if flip && let Some(l) = n.find("layer") {
        other_side(e, s, l);
    }
    Ok(())
}

/// Swap the layers named in `list` for those across the board.
fn other_side<'a>(e: &mut Edits<'a>, s: &Sides, list: Ref<'a>) {
    let copper: Vec<&str> = s.lm(false).copper.iter().map(|c| c.1.as_str()).collect();
    for l in list.children().skip(1) {
        let Some(name) = l.text() else { continue };
        let new = match copper.iter().position(|c| *c == name) {
            Some(i) => copper[copper.len() - 1 - i].to_string(),
            None => match name.split_once('.') {
                Some(("F", k)) => format!("B.{k}"),
                Some(("B", k)) => format!("F.{k}"),
                _ => continue,
            },
        };
        if new != name {
            e.replace(l, &Node::Str(new));
        }
    }
}

/// Set the text `c` as seen from the other side (`flip`), or on the other side of its point (`across`).
fn justified<'a>(e: &mut Edits<'a>, c: Ref<'a>, flip: bool, across: bool) {
    let Some(effects) = c.find("effects").filter(|_| flip || across) else { return };
    let Some(j) = effects.find("justify") else {
        if flip {
            e.append(effects, &node("justify").atom("mirror"));
        }
        return;
    };
    let old = j.to_node();
    let Node::List(mut v) = old.clone() else { return };
    if across {
        for w in v.iter_mut().skip(1) {
            let to = match w.text() {
                Some("left") => "right",
                Some("right") => "left",
                Some("top") => "bottom",
                Some("bottom") => "top",
                _ => continue,
            };
            *w = Node::Atom(to.into());
        }
    }
    if flip {
        let had = v.len();
        v.retain(|w| w.text() != Some("mirror"));
        if v.len() == had {
            v.push(Node::Atom("mirror".into()));
        }
    }
    let new = Node::List(v);
    match &new {
        Node::List(v) if v.len() < 2 => e.remove(j),
        _ if new != old => e.replace(j, &new),
        _ => {}
    }
}

/// What the pad `c`, or a layer of its padstack, has in its own frame, seen from the other side.
fn mirrored<'a>(e: &mut Edits<'a>, c: Ref<'a>) {
    let down = |n: Ref<'a>, i: usize| n.arg(i).zip(n.nm(i)).filter(|(_, v)| *v != 0).map(|(r, v)| (r, super::merge::length(-v)));
    let offset = c.find("offset").or_else(|| c.find("drill")?.find("offset")).and_then(|o| down(o, 1));
    let delta = c.find("rect_delta").and_then(|d| down(d, 1));
    offset.into_iter().chain(delta).for_each(|(r, n)| e.replace(r, &n));
    if let Some(ch) = c.find("chamfer") {
        for w in ch.children().skip(1) {
            let new = match w.raw().split_once('_') {
                Some(("top", s)) => format!("bottom_{s}"),
                Some(("bottom", s)) => format!("top_{s}"),
                _ => continue,
            };
            e.replace(w, &Node::Atom(new));
        }
    }
    if let Some(p) = c.find("primitives") {
        points(e, p, &|(x, y)| (x, -y));
    }
}
