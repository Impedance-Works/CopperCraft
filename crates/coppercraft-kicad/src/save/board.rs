//! Edits of a board, written into its KiCad file.

use super::item::{Log, Piece, Writer, faced, object};
use super::merge::{ten, with, without};
use super::part;
use crate::layers::{FIXED_LAYERS, LayerMap};
use crate::pcb::{BoardItems, drawn};
use crate::project::outline::ends;
use crate::sexpr::{Doc, Edits, Node, Ref, node};
use crate::util::{mm, sanitize};
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Board, Component, Edge, Item, Kind, Layer, Pour, RegionKind};
use coppercraft_model::{Id, Origin};
use std::collections::{HashMap, HashSet};

/// Which KiCad object a thing of ours is, and which piece of it.
pub(super) type Key = (String, u32);

pub(super) fn key(o: &Option<Origin>) -> Option<Key> {
    o.as_ref().filter(|o| !o.stream.is_empty()).map(|o| (o.stream.clone(), o.index))
}

/// A board as it was read and as it is now.
pub(super) struct Sides<'a> {
    pub was: &'a Board,
    pub now: &'a Board,
    pub lm: LayerMap,
    /// KiCad's names of the nets of each.
    names: [Vec<String>; 2],
    /// The writer's own table of net names, empty as [`ten`] puts in KiCad's.
    pub none: HashMap<String, String>,
}

impl<'a> Sides<'a> {
    fn new(was: &'a Board, now: &'a Board, names: &[String]) -> Sides<'a> {
        let known: HashMap<&str, &String> = was.nets.iter().map(|n| n.name.as_str()).zip(names).collect();
        let new = now.nets.iter().map(|n| known.get(n.name.as_str()).map_or(&n.name, |n| *n).clone()).collect();
        Sides { was, now, lm: LayerMap { imported: true, ..LayerMap::new(was) }, names: [names.to_vec(), new], none: HashMap::new() }
    }

    pub fn board(&self, now: bool) -> &'a Board {
        if now { self.now } else { self.was }
    }

    pub fn names(&self, now: bool) -> &[String] {
        &self.names[usize::from(now)]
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
}

struct OnBoard<'a> {
    s: &'a Sides<'a>,
    items: [BoardItems<'a>; 2],
}

impl Writer for OnBoard<'_> {
    fn nodes(&self, now: bool, it: &Item) -> Vec<Node> {
        let lm = &self.s.lm;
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

/// The KiCad ids that more than one object has: which of them a thing is cannot be told.
fn repeated(root: Ref) -> (HashSet<String>, HashSet<String>) {
    let (mut all, mut twice) = (HashSet::new(), HashSet::new());
    let mut note = |n: Ref| {
        if let Some(u) = n.value("uuid").map(|u| u.into_owned())
            && !all.insert(u.clone())
        {
            twice.insert(u);
        }
    };
    for n in root.lists() {
        note(n);
        if n.head() == "footprint" {
            n.lists().for_each(&mut note);
        }
    }
    (all, twice)
}

/// The text of a KiCad board with what differs between `was`, which it was read as, and `now`.
pub(super) fn save(text: &str, was: &Board, now: &Board, names: &[String], extra: &Extra, log: &mut Log) -> Result<String, String> {
    let s = Sides::new(was, now, names);
    let same = |a: &LayerMap, b: &LayerMap| a.copper.iter().map(|c| c.0).eq(b.copper.iter().map(|c| c.0));
    if !same(&s.lm, &LayerMap::new(now)) {
        return Err(format!("the board has {} copper layers in KiCad and {} here, which cannot be saved into the KiCad files yet; set the number of layers in KiCad (Board Setup > Physical Stackup) and import the project again, or export the project as new KiCad files", s.lm.copper.len(), LayerMap::new(now).copper.len()));
    }
    let doc = Doc::parse(text)?;
    let root = doc.root();
    let (uuids, twice) = repeated(root);
    log.uuids.extend(uuids);
    let mut e = Edits::new(&doc);
    let removed = [was, now].map(|b| move |id: Id, _: Point, pad: Option<&str>| b.stripped_layers(id, pad).to_vec());
    let w = OnBoard { s: &s, items: [BoardItems::new(&s.lm, was, &s.none, &removed[0]), BoardItems::new(&s.lm, now, &s.none, &removed[1])] };
    let Grouped { of: mut groups, new, gone } = grouped(&w, was.items.iter().map(|i| &**i), now.items.iter().map(|i| &**i));
    let parts: HashMap<String, &Component> = was.components.iter().filter_map(|c| Some((key(&c.origin)?.0, &**c))).collect();
    let (twins, new_parts) = known(was.components.iter().map(|c| &**c), now.components.iter().map(|c| &**c), |c: &Component| &c.origin);
    let mut moved = HashMap::new();
    for n in root.lists() {
        let Some(uuid) = n.value("uuid").filter(|u| !twice.contains(&**u)) else { continue };
        if n.head() == "footprint" {
            let Some(c) = parts.get(&*uuid).copied() else { continue };
            match key(&c.origin).and_then(|k| twins.get(&k).copied()) {
                Some(now) => {
                    let fitted = ((extra.fitted)(false, c), (extra.fitted)(true, now));
                    part::edit(&mut e, &s, n, c, now, (fitted, &twice), log);
                    if now.placement != c.placement {
                        log.moved.insert(uuid.to_string());
                        moved.insert(uuid.to_string(), (c, now));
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
            e.append(root, &n);
        }
    }
    for c in new_parts {
        let n = part::new(&s, root, c, (extra.path)(c).as_deref(), (extra.fitted)(true, c), log);
        e.append(root, &n);
    }
    outline(&mut e, root, &s, log);
    let text = e.apply()?;
    let text = priorities(&text, &s, &twice, log)?;
    let text = part::place(&text, &s, &moved)?;
    let text = groups_kept(&text, log)?;
    if text == doc.text() { Ok(text) } else { layers_listed(&text) }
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
        let name = s.lm.name(*layer, false);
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
    let mut e = Edits::new(&doc);
    let lists: Vec<(Ref, Vec<Ref>)> = doc.root().lists().filter(|g| matches!(g.head(), "group" | "generated")).filter_map(|g| Some((g, g.find("members")?.children().skip(1).collect()))).collect();
    let has = |m: &Ref, ids: &HashSet<String>| m.text().is_some_and(|t| ids.contains(&*t));
    // A group can be in another one.
    let mut empty: HashSet<usize> = HashSet::new();
    while let Some(i) = (0..lists.len()).find(|i| !empty.contains(i) && !lists[*i].1.is_empty() && lists[*i].1.iter().all(|m| has(m, &log.gone))) {
        empty.insert(i);
        log.gone.extend(lists[i].0.value("uuid").map(|u| u.into_owned()));
        e.remove(lists[i].0);
    }
    for (_, (g, members)) in lists.iter().enumerate().filter(|(i, _)| !empty.contains(i)) {
        members.iter().filter(|m| has(m, &log.gone)).for_each(|m| e.remove(*m));
        if g.head() == "generated" && members.iter().any(|m| has(m, &log.gone) || has(m, &log.changed)) {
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

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 10 && (a.y - b.y).abs() <= 10
}

/// Whether two edges are one, in either direction.
pub(super) fn same_edge(a: &Edge, b: &Edge) -> bool {
    match (a, b) {
        (Edge::Line { a, b }, Edge::Line { a: c, b: d }) => near(*a, *c) && near(*b, *d) || near(*a, *d) && near(*b, *c),
        (Edge::Arc { arc: a }, Edge::Arc { arc: b }) => {
            let ends = near(a.start_point(), b.start_point()) && near(a.end_point(), b.end_point()) || near(a.start_point(), b.end_point()) && near(a.end_point(), b.start_point());
            // Three points are an arc. The centre worked out from them is far off for a shallow one.
            match (a.is_circle(), b.is_circle()) {
                (true, true) => near(a.centre, b.centre) && (a.radius - b.radius).abs() <= 10,
                (false, false) => ends && near(a.mid_point(), b.mid_point()),
                _ => false,
            }
        }
        _ => false,
    }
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
}
