//! Net labels as KiCad's. Its plain label is text on the wire, as ours is, but names a net only on
//! its own sheet (`/SDA`). Its global label gives the net our plain name on every sheet, but is a
//! box the wire must not run through. A net whose labels are all on one sheet of a used-once sheet
//! is all plain, and KiCad names it by its sheet path. A name that joins several sheets, or one
//! KiCad names by its own rules, keeps one global label on a sheet where its box has room, and its
//! other labels are plain.

use crate::fields::TEXT_MM;
use crate::util::quarter;
use coppercraft_connect::channels::Design;
use coppercraft_connect::{NetScope, Netlist, PinRef, entry_point, net_scope, port_ends};
use coppercraft_model::contact::{Contacts, ROUNDING};
use coppercraft_model::geom::{Point, Rect, distance_to_segment, mm, pt};
use coppercraft_model::sch::{Kind, Label, LabelRoom, PinType, Sheet, parse_overbar};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// How a net label is written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Written {
    pub local: bool,
    pub at: Point,
    pub angle: f64,
}

/// The label as drawn: its angle says which way the text runs from its point.
pub fn as_drawn(l: &Label, local: bool) -> Written {
    let (angle, (x, _)) = l.readable();
    Written { local, at: l.at, angle: quarter(if x > 0.75 { angle + 180.0 } else { angle }) }
}

/// Names whose labels all stay global: names on a net with more than one name, members of a bus,
/// and nets named by a port, sheet entry, power port or hidden power pin, because KiCad picks the
/// name of such a net by its own rules. Each with whether a net has another name beside it.
pub fn entangled(design: &Design, nets: &Netlist) -> HashMap<String, bool> {
    let mut on: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut out: HashSet<String> = HashSet::new();
    let pins: HashMap<&PinRef, &str> = nets.nets.iter().flat_map(|n| n.pins.iter().map(|p| (p, n.name.as_str()))).collect();
    for (si, sheet) in design.project.sheets.iter().enumerate() {
        for i in &sheet.items {
            let name = match &i.kind {
                Kind::NetLabel(l) => &l.text,
                Kind::Port(p) => &p.name,
                Kind::PowerPort(p) => &p.net,
                Kind::SheetSymbol(ss) => {
                    for (k, e) in ss.entries.iter().enumerate() {
                        if let Some((_, Some(net))) = nets.entries.get(&(si, i.id, k)) {
                            out.insert(net.clone());
                            out.insert(e.name.clone());
                            on.entry(net.as_str()).or_default().insert(&e.name);
                        }
                    }
                    continue;
                }
                Kind::Component(c) => {
                    for p in c.symbol.pins.iter().filter(|p| p.hidden && p.electrical == PinType::Power) {
                        if let Some(net) = pins.get(&PinRef { designator: c.designator.clone(), pin: p.number.clone() }) {
                            out.insert((*net).to_string());
                            out.insert(p.name.clone());
                            on.entry(net).or_default().insert(&p.name);
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            let members = coppercraft_connect::expand(name);
            if members.len() > 1 {
                out.extend(members);
                out.insert(name.clone());
            }
            if let Some(net) = nets.items.get(&(si, i.id)) {
                if !matches!(&i.kind, Kind::NetLabel(_)) {
                    out.insert(net.clone());
                    out.insert(name.clone());
                }
                on.entry(net).or_default().insert(name);
            }
        }
    }
    let mixed = on.into_values().filter(|names| names.len() > 1).flatten().map(str::to_string).chain(unpinned_names(design));
    out.into_iter().map(|n| (n, false)).collect::<HashMap<_, _>>().into_iter().chain(mixed.map(|n| (n, true))).collect()
}

/// Names of labels joined by wires on a sheet with no part pins, so the netlist does not list them.
fn unpinned_names(design: &Design) -> HashSet<String> {
    let mut out = HashSet::new();
    for sheet in &design.project.sheets {
        let wires: Vec<(usize, &[Point])> = sheet.items.iter().filter_map(|i| if let Kind::Wire { points, .. } = &i.kind { Some(points.as_slice()) } else { None }).enumerate().collect();
        let labels: Vec<(&str, Point)> = sheet.items.iter().filter_map(|i| if let Kind::NetLabel(l) = &i.kind { Some((l.text.as_str(), l.at)) } else { None }).collect();
        if labels.len() < 2 {
            continue;
        }
        let n = wires.len() + labels.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        let join = |parent: &mut [usize], a: usize, b: usize| {
            let (a, b) = (find(parent, a), find(parent, b));
            if a != b {
                parent[a.max(b)] = a.min(b);
            }
        };
        let points: Vec<(usize, Point, bool)> = labels.iter().enumerate().map(|(k, &(_, p))| (wires.len() + k, p, true)).collect();
        let contacts = Contacts::new(sheet, wires.iter().copied(), &points);
        for (k, (_, w)) in wires.iter().enumerate() {
            for p in [w.first(), w.last()].into_iter().flatten() {
                for (m, _) in contacts.touching(k, *p, true) {
                    join(&mut parent, k, m);
                }
            }
        }
        for (k, &(_, p)) in labels.iter().enumerate() {
            let me = wires.len() + k;
            for (m, _) in contacts.touching(me, p, false) {
                join(&mut parent, me, m);
            }
        }
        let mut groups: HashMap<usize, HashSet<&str>> = HashMap::new();
        for (k, &(name, _)) in labels.iter().enumerate() {
            groups.entry(find(&mut parent, wires.len() + k)).or_default().insert(name);
        }
        for names in groups.into_values().filter(|names| names.len() > 1) {
            out.extend(names.into_iter().map(str::to_string));
        }
    }
    out
}

/// In Flat scope, names of the labels of each compiled sheet that share a net with a label of the
/// same name on another sheet. Those are joined only through flat bus ports, so KiCad needs them
/// as global labels to keep the join. A net with a port of its own is joined by that already, and
/// a second global name would only make KiCad choose between them.
pub fn flat_globals(design: &Design, nets: &Netlist) -> HashMap<usize, HashSet<String>> {
    let mut on: HashMap<&str, Vec<(usize, &str)>> = HashMap::new();
    let mut ported: HashSet<&str> = HashSet::new();
    for (si, sheet) in design.project.sheets.iter().enumerate() {
        for i in &sheet.items {
            let Some(net) = nets.items.get(&(si, i.id)) else { continue };
            match &i.kind {
                Kind::NetLabel(l) => on.entry(net.as_str()).or_default().push((si, l.text.as_str())),
                Kind::Port(p) if coppercraft_connect::expand(&p.name).len() == 1 => _ = ported.insert(net.as_str()),
                _ => {}
            }
        }
    }
    on.retain(|net, _| !ported.contains(net));
    let mut out: HashMap<usize, HashSet<String>> = HashMap::new();
    for (net, labels) in on {
        for &(si, text) in &labels {
            if net == text && labels.iter().any(|&(other, name)| other != si && name == text) {
                out.entry(si).or_default().insert(text.to_string());
            }
        }
    }
    out
}

/// Names whose labels are all plain: every label of the name is on one sheet, that sheet is used
/// once, and the name is not entangled.
pub fn plain_names(design: &Design, entangled: &HashMap<String, bool>) -> HashSet<String> {
    let mut sheets: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for (si, sheet) in design.project.sheets.iter().enumerate() {
        for i in &sheet.items {
            if let Kind::NetLabel(l) = &i.kind {
                sheets.entry(l.text.as_str()).or_default().insert(si);
            }
        }
    }
    sheets.into_iter().filter_map(|(name, on)| {
        if entangled.contains_key(name) || on.len() != 1 {
            return None;
        }
        let si = *on.iter().next()?;
        let drawn = design.instances.get(si)?.sheet;
        (design.uses(drawn).count() == 1).then(|| name.to_string())
    }).collect()
}

/// A name as KiCad writes it in a net name: a slash inside it is `{slash}`, and a literal brace
/// word (`{slash}`) has its brace written `{brace}` so it stays apart from the slash.
pub fn escaped(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(c) = rest.chars().next() {
        if c == '/' {
            out.push_str("{slash}");
        } else if c == '{' && crate::project::nets::ESCAPED.iter().any(|(w, _)| rest[1..].strip_prefix(w).is_some_and(|r| r.starts_with('}'))) {
            out.push_str("{brace}");
        } else {
            out.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// An automatic net name as KiCad writes it: a slash inside the brackets is `{slash}`.
fn automatic(name: &str) -> Option<String> {
    let prefix = ["Net-(", "unconnected-("].into_iter().find(|p| name.starts_with(*p))?;
    Some(format!("{prefix}{})", escaped(name.strip_prefix(prefix)?.strip_suffix(')')?)))
}

/// The sheet symbol names above each compiled sheet, root first: empty for the root sheet.
fn sheet_paths(design: &Design) -> Vec<Vec<String>> {
    let sheets = &design.project.sheets;
    let mut children: Vec<Vec<(usize, String)>> = vec![vec![]; sheets.len()];
    let mut opened = vec![false; sheets.len()];
    for (si, sheet) in sheets.iter().enumerate() {
        for (ii, item) in sheet.items.iter().enumerate() {
            let Kind::SheetSymbol(ss) = &item.kind else { continue };
            let Some(c) = coppercraft_connect::child_sheet(&design.project, ss).filter(|&c| c != si) else { continue };
            let name = match design.repeats.get(&(si, ii)) {
                Some(r) => format!("{}{}", coppercraft_connect::channels::symbol_name(&ss.name), r.index),
                None => ss.name.clone(),
            };
            children[si].push((c, name));
            opened[c] = true;
        }
    }
    let tops: Vec<usize> = (0..sheets.len()).filter(|&i| !opened[i]).collect();
    let drawn_count = design.instances.iter().map(|i| i.sheet + 1).max().unwrap_or(0);
    let top_drawn: Vec<usize> = tops.iter().filter_map(|&i| design.instances.get(i).map(|x| x.sheet)).collect();
    let has_children = children.iter().enumerate().any(|(si, c)| !c.is_empty() && design.instances.get(si).is_some());
    let root = (top_drawn.len() == 1 && (drawn_count == 1 || has_children)).then(|| top_drawn[0]);
    let mut out = vec![Vec::new(); sheets.len()];
    let mut stack: Vec<(usize, Vec<String>)> = vec![];
    for &si in tops.iter().rev() {
        let drawn = design.instances.get(si).map_or(si, |i| i.sheet);
        let path = if root == Some(drawn) {
            vec![]
        } else {
            let name = if sheets[si].name.is_empty() { format!("sheet{}", drawn + 1) } else { sheets[si].name.clone() };
            vec![name]
        };
        stack.push((si, path));
    }
    let mut seen = vec![false; sheets.len()];
    while let Some((si, path)) = stack.pop() {
        if seen[si] {
            continue;
        }
        seen[si] = true;
        out[si] = path.clone();
        for (c, name) in &children[si] {
            let mut next = path.clone();
            next.push(name.clone());
            stack.push((*c, next));
        }
    }
    out
}

/// KiCad's name for each net of `nets` that differs from ours: a net named only by plain labels
/// takes the path of its sheet (`/SDA`, `/Power/SDA`); a global label or an entangled net keeps our
/// name, until [`as_written`] finds KiCad's.
pub fn kicad_names(design: &Design, nets: &Netlist) -> HashMap<String, String> {
    let project = &*design.project;
    let entangled = entangled(design, nets);
    let plain = plain_names(design, &entangled);
    let paths = sheet_paths(design);
    let global = !coppercraft_connect::hierarchical(project);
    let own_names = net_scope(project) == NetScope::KiCad;
    let mut labels: HashMap<&str, (usize, &str)> = HashMap::new();
    for (si, sheet) in project.sheets.iter().enumerate() {
        for i in &sheet.items {
            let Kind::NetLabel(l) = &i.kind else { continue };
            if let Some(net) = nets.items.get(&(si, i.id)) {
                labels.entry(net.as_str()).or_insert((si, l.text.as_str()));
            }
        }
    }
    let mut out = HashMap::new();
    for net in &nets.nets {
        if entangled.contains_key(&net.name) {
            // In KiCad's own scope the name is KiCad's already, its path's slashes and all.
            if own_names {
                continue;
            }
            let name = escaped(&net.name);
            if name != net.name {
                out.insert(net.name.clone(), name);
            }
            continue;
        }
        let Some(&(si, text)) = labels.get(net.name.as_str()) else { continue };
        let name = if global && !plain.contains(text) {
            escaped(text)
        } else {
            let mut name = String::from("/");
            for seg in &paths[si] {
                name.push_str(&escaped(seg));
                name.push('/');
            }
            name.push_str(&escaped(text));
            name
        };
        if name != net.name {
            out.insert(net.name.clone(), name);
        }
    }
    out
}

/// `names` with KiCad's name for each net, as `written`, the netlist of the sheets we wrote, has it
/// at the net's pins: it names a net without a label after one of its pins, and picks by its own
/// rules among the names of an entangled one. A net KiCad has in pieces, or as one with another of
/// ours, stays as it was.
pub fn as_written(names: &mut HashMap<String, String>, nets: &Netlist, written: &Netlist) {
    // Parts not yet numbered share a designator, so one pin's name can be on several nets.
    let mut at: HashMap<&PinRef, Vec<&str>> = HashMap::new();
    written.nets.iter().for_each(|n| n.pins.iter().for_each(|p| at.entry(p).or_default().push(&n.name)));
    let mut found: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut theirs: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for net in &nets.nets {
        for name in net.pins.iter().filter_map(|p| at.get(p)).flatten() {
            found.entry(name).or_default().insert(&net.name);
            theirs.entry(&net.name).or_default().insert(name);
        }
    }
    for (net, all) in theirs {
        if let (1, Some(name)) = (all.len(), all.first())
            && found[name].len() == 1
        {
            let kicad = automatic(name);
            let keep = kicad.is_some() && names.get(net).is_some_and(|n| automatic(n).is_none());
            if !keep {
                let name = kicad.unwrap_or_else(|| (*name).to_string());
                if name.as_str() == net { names.remove(net) } else { names.insert(net.into(), name) };
            }
        }
    }
}

/// The ports that name a net, where a sheet above calls it something else.
#[derive(Debug, Default)]
pub struct Under {
    pub ports: BTreeSet<String>,
    /// Whether such a sheet is below the top one, and what it calls the net.
    pub deep: bool,
    pub above: BTreeSet<String>,
}

/// [`Under`] by our net name.
pub type UnderPorts = BTreeMap<String, Under>;

fn called(names: &mut HashMap<String, String>, net: &str, name: String) {
    if name == net { names.remove(net) } else { names.insert(net.into(), name) };
}

/// KiCad's names for the nets in `under`: the port's, under a label of the top sheet; the first by
/// spelling of the port's and the labels', under a sheet further down. A power name stays.
pub fn named_by_ports(names: &mut HashMap<String, String>, design: &Design, nets: &Netlist, under: &UnderPorts) {
    let powered: HashSet<&str> = (design.project.sheets.iter().enumerate())
        .flat_map(|(si, s)| s.items.iter().filter(|i| matches!(i.kind, Kind::PowerPort(_))).filter_map(move |i| nets.items.get(&(si, i.id)).map(String::as_str)))
        .collect();
    for (net, u) in under.iter().filter(|(net, _)| !powered.contains(net.as_str())) {
        let all = u.ports.iter().chain(u.above.iter().filter(|_| u.deep));
        if let Some(name) = all.map(|n| escaped(n)).min() {
            called(names, net, name);
        }
    }
}

/// A power port, port or label spelled like KiCad's own name for a net with no name keeps that name,
/// and the net that would have had it is numbered.
pub fn automatic_look_alikes(names: &mut HashMap<String, String>, design: &Design, nets: &Netlist) {
    let mut drawn: HashMap<&str, &str> = HashMap::new();
    let mut named: HashSet<&str> = HashSet::new();
    for (si, sheet) in design.project.sheets.iter().enumerate() {
        for i in &sheet.items {
            let (text, bare) = match &i.kind {
                Kind::NetLabel(l) => (&l.text, false),
                Kind::Port(p) => (&p.name, false),
                Kind::PowerPort(p) => (&p.net, true),
                _ => continue,
            };
            let Some(net) = nets.items.get(&(si, i.id)) else { continue };
            named.insert(net);
            // A label's net is named with its sheet's path, which no automatic name has.
            if bare && automatic(text).is_some() {
                drawn.insert(net, text);
            }
        }
    }
    if drawn.is_empty() {
        return;
    }
    let taken: HashSet<String> = drawn.values().filter_map(|t| automatic(t)).collect();
    drawn.iter().for_each(|(net, text)| called(names, net, automatic(text).unwrap_or_default()));
    let mut used = taken.clone();
    used.extend(nets.nets.iter().map(|n| names.get(&n.name).unwrap_or(&n.name).clone()));
    for net in nets.nets.iter().filter(|n| !named.contains(n.name.as_str())) {
        let name = names.get(&net.name).unwrap_or(&net.name);
        // Ours may have numbered it already.
        let base = name.rsplit_once('_').filter(|(_, k)| k.parse::<u32>().is_ok()).map_or(name.as_str(), |x| x.0);
        let Some(base) = [name.as_str(), base].into_iter().find(|b| taken.contains(*b)) else { continue };
        let free = (1..).map(|k| format!("{base}_{k}")).find(|n| !used.contains(n)).unwrap_or_default();
        used.insert(free.clone());
        called(names, &net.name, free);
    }
}

/// The way from `a` to `b`, to the nearest quarter turn.
fn heading(a: Point, b: Point) -> f64 {
    let d = b - a;
    quarter((d.y as f64).atan2(d.x as f64).to_degrees())
}

/// The box KiCad draws round a global label.
fn flag(text: &str, at: Point, angle: f64) -> Rect {
    let long = mm(TEXT_MM * (0.95 * parse_overbar(text).0.chars().count() as f64 + 1.2));
    let half = mm(TEXT_MM * 0.8);
    Rect::new(at + pt(0, -half).rotated(angle), at + pt(long, half).rotated(angle))
}

/// Where a label's text or box is in KiCad, which draws a plain label a little above its wire (left
/// of an upright one).
fn area(text: &str, w: &Written) -> Rect {
    if !w.local {
        return flag(text, w.at, w.angle);
    }
    let long = flag(text, Point::default(), 0.0).max.x * if w.angle >= 180.0 { -1 } else { 1 };
    let (low, high) = (mm(TEXT_MM * 0.3), mm(TEXT_MM * 1.4));
    Rect::new(w.at + pt(0, low).rotated(w.angle % 180.0), w.at + pt(long, high).rotated(w.angle % 180.0))
}

/// A sheet while its labels are given places.
struct Places<'a> {
    sheet: &'a Sheet,
    room: LabelRoom,
    /// Each net label as it is written so far, by its place in the items.
    written: HashMap<usize, (&'a str, Written)>,
}

impl Places<'_> {
    fn wires(&self) -> impl Iterator<Item = &Vec<Point>> {
        self.sheet.items.iter().filter_map(|i| if let Kind::Wire { points, .. } | Kind::Bus { points, .. } = &i.kind { Some(points) } else { None })
    }

    /// The ways wires and pins leave `q`.
    fn taken(&self, q: Point) -> Vec<f64> {
        let near = |p: Point| p.distance(q) <= ROUNDING;
        let mut out: Vec<f64> = vec![];
        for w in self.wires().flat_map(|p| p.windows(2)).filter(|w| distance_to_segment(q, w[0], w[1]) <= ROUNDING) {
            out.extend(w.iter().filter(|&&p| !near(p)).map(|&p| heading(q, p)));
        }
        for c in self.sheet.items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { Some(c) } else { None }) {
            let pins = c.symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == c.part) && p.length > 0);
            out.extend(pins.filter(|p| near(c.placement.apply(p.hot()))).map(|p| heading(q, c.placement.apply(p.at))));
        }
        out
    }

    /// Whether only the end of one wire is at `q`, so a label can be put there.
    fn free_end(&self, q: Point) -> bool {
        let near = |p: Point| p.distance(q) <= ROUNDING;
        self.taken(q).len() == 1
            && !self.sheet.items.iter().any(|i| match &i.kind {
                Kind::Component(c) => c.symbol.pins.iter().any(|p| near(c.placement.apply(p.hot()))),
                Kind::NetLabel(l) => near(l.at),
                Kind::PowerPort(p) => near(p.at),
                Kind::Port(p) => port_ends(p).into_iter().any(near),
                Kind::SheetSymbol(s) => s.entries.iter().any(|e| near(entry_point(s, e))),
                Kind::BusEntry { a, b } => near(*a) || near(*b),
                Kind::NoErc { at, .. } => near(*at),
                _ => false,
            })
    }

    /// Whether the box of label `ii`, written at `at`, is clear of everything else.
    fn clear(&self, ii: usize, text: &str, at: Point, angle: f64) -> bool {
        let mine = flag(text, at, angle);
        let inner = mine.inflate(-100_000);
        self.room.free(mine) && !self.written.iter().any(|(&k, (t, w))| k != ii && area(t, w).intersects(&inner))
    }

    /// Whether the box of another name's label is over `name` written as `plain`.
    fn boxed_over(&self, name: &str, plain: &Written) -> bool {
        let r = area(name, plain).inflate(-100_000);
        self.written.values().any(|(t, w)| *t != name && !w.local && flag(t, w.at, w.angle).intersects(&r))
    }

    /// The best place for label `ii` as a global one, and how good it is (less is better): where it
    /// is with the box off its wire, else a free end of the wire facing away, else standing on the
    /// wire at right angles, there or further along. Places with room for the box come first.
    fn global(&self, ii: usize, l: &Label) -> ((bool, usize), Written) {
        let own = as_drawn(l, false);
        let here = |angle: f64| Written { angle: quarter(angle), ..own };
        let taken = self.taken(l.at);
        let off = |w: &Written| !taken.contains(&w.angle);
        // Each with its rank, so the labels of one name can be compared too.
        let mut tries: Vec<(usize, Written)> = [own, here(0.0), here(180.0)].into_iter().filter(off).map(|w| (0, w)).collect();
        // Where wires cross, the label is what joins them, so it stays there.
        let mut through = self.wires().filter(|p| p.windows(2).any(|w| distance_to_segment(l.at, w[0], w[1]) <= ROUNDING));
        let wire = through.next().filter(|_| through.next().is_none());
        if let Some(points) = wire {
            for end in [points.first(), points.last()].into_iter().flatten().filter(|&&q| self.free_end(q)) {
                tries.push((1, Written { at: *end, angle: quarter(self.taken(*end)[0] + 180.0), ..own }));
            }
        }
        tries.extend([here(90.0), here(270.0)].into_iter().filter(off).map(|w| (2, w)));
        if let Some(w) = wire.and_then(|p| p.windows(2).find(|w| distance_to_segment(l.at, w[0], w[1]) <= ROUNDING)) {
            let along = pt(mm(TEXT_MM), 0).rotated(heading(w[0], w[1]));
            for k in 1..=8 {
                for at in [l.at + along * k, l.at - along * k] {
                    // Off the wire's own ends, where other things join it. A sloped wire's points are
                    // rounded in the file, so a label along one could end up beside it.
                    let straight = w[0].x == w[1].x || w[0].y == w[1].y;
                    if straight && distance_to_segment(at, w[0], w[1]) <= ROUNDING && w.iter().all(|p| p.distance(at) > ROUNDING) {
                        let taken = self.taken(at);
                        // More or fewer than the wire's two ways: another thing joins it here.
                        if taken.len() != 2 {
                            continue;
                        }
                        tries.extend([90.0, 270.0].map(|a| Written { at, ..here(a) }).into_iter().filter(|w| !taken.contains(&w.angle)).map(|w| (2 + k as usize, w)));
                    }
                }
            }
        }
        tries.into_iter().map(|(rank, w)| ((!self.clear(ii, &l.text, w.at, w.angle), rank), w)).min_by_key(|t| t.0).unwrap_or(((true, usize::MAX), own))
    }
}

/// How each net label of `sheet` is written, by its place in the items, where names reach every
/// sheet. `entangled` are the names whose labels stay global and `plain` those whose labels are all
/// plain.
pub fn place(sheet: &Sheet, entangled: &HashMap<String, bool>, plain: &HashSet<String>) -> HashMap<usize, Written> {
    let mut by_name: BTreeMap<&str, Vec<(usize, &Label)>> = BTreeMap::new();
    let mut carried: HashSet<&str> = HashSet::new();
    for (ii, i) in sheet.items.iter().enumerate() {
        match &i.kind {
            Kind::NetLabel(l) => by_name.entry(&l.text).or_default().push((ii, l)),
            // These are global in KiCad too, so they give a net with no other name its name.
            Kind::Port(p) => { carried.insert(&p.name); }
            Kind::PowerPort(p) => { carried.insert(&p.net); }
            _ => {}
        }
    }
    let mut bare = sheet.clone();
    bare.items.retain(|i| !matches!(i.kind, Kind::NetLabel(_)));
    let mut places = Places { sheet, room: LabelRoom::new(&bare), written: HashMap::new() };
    places.written.extend(by_name.iter().flat_map(|(&name, labels)| labels.iter().map(move |&(ii, l)| (ii, (name, as_drawn(l, true))))));
    by_name.retain(|name, _| !plain.contains(*name) && (entangled.get(*name) == Some(&true) || !carried.contains(name)));
    // Three times: a box has no room above a plain label's text but has above another box, so what is
    // clear goes first, and what never is clear is written last where it is least bad.
    for last in [false, false, true] {
        for (&name, labels) in &by_name {
            let all = entangled.contains_key(name);
            let mut best: Vec<_> = labels.iter().map(|&(ii, l)| {
                let ((blocked, rank), w) = places.global(ii, l);
                let under = !all && labels.iter().any(|&(k, l)| k != ii && places.boxed_over(name, &as_drawn(l, true)));
                ((usize::from(blocked) + usize::from(under), rank), ii, w)
            }).collect();
            if !all {
                best = best.into_iter().min_by_key(|b| b.0).into_iter().collect();
            }
            places.written.extend(labels.iter().map(|&(ii, l)| (ii, (name, as_drawn(l, true)))));
            places.written.extend(best.into_iter().filter(|b| last || b.0.0 == 0).map(|(_, ii, w)| (ii, (name, w))));
        }
    }
    places.written.into_iter().map(|(ii, (_, w))| (ii, w)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(name: &str, pins: &[&str]) -> coppercraft_connect::Net {
        coppercraft_connect::Net { name: name.into(), pins: pins.iter().map(|p| PinRef { designator: "IC?".into(), pin: (*p).into() }).collect() }
    }

    fn list(nets: Vec<coppercraft_connect::Net>) -> Netlist {
        Netlist { nets, ..Default::default() }
    }

    #[test]
    fn a_net_keeps_its_name_where_kicad_has_it_under_two() {
        // Two unnumbered parts: pin 10 is on ground on one and unconnected on the other, and
        // ground is one net with a supply in KiCad.
        let ours = list(vec![net("GND", &["10", "11"]), net("VCC", &["1"])]);
        let written = list(vec![net("GND2", &["10", "11", "1"]), net("unconnected-(IC?-Pad10)", &["10"])]);
        let mut names = HashMap::new();
        as_written(&mut names, &ours, &written);
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn a_slash_in_an_automatic_name_is_escaped() {
        let ours = list(vec![net("N", &["1"])]);
        let written = list(vec![net("Net-(R1-A/B)", &["1"])]);
        let mut names = HashMap::new();
        as_written(&mut names, &ours, &written);
        assert_eq!(names.get("N").map(String::as_str), Some("Net-(R1-A{slash}B)"));
        assert_eq!(automatic("Net-(R1-A/B)").as_deref(), Some("Net-(R1-A{slash}B)"));
        assert_eq!(automatic("unconnected-(U1-A/B-Pad1)").as_deref(), Some("unconnected-(U1-A{slash}B-Pad1)"));
    }

    #[test]
    fn a_literal_escape_word_stays_apart_from_the_sign() {
        for name in ["A/B", "A{slash}B", "A{brace}B", "~{RST}", "${X}", "{x}"] {
            assert_eq!(crate::project::nets::unescaped(&escaped(name)), name, "{name}");
        }
        assert_eq!((escaped("A/B"), escaped("A{slash}B")), ("A{slash}B".to_string(), "A{brace}slash}B".to_string()));
    }

    #[test]
    fn a_hierarchical_name_stays_as_it_is() {
        let ours = list(vec![net("SIG", &["1"])]);
        let written = list(vec![net("/sheet/SIG", &["1"])]);
        let mut names = HashMap::new();
        as_written(&mut names, &ours, &written);
        assert_eq!(names.get("SIG").map(String::as_str), Some("/sheet/SIG"));
    }

    #[test]
    fn a_pin_name_does_not_replace_a_name_from_a_label() {
        let ours = list(vec![net("{x}", &["1"])]);
        let written = list(vec![net("Net-(IC?-A)", &["1"])]);
        let mut names = HashMap::from([("{x}".to_string(), "/{x}".to_string())]);
        as_written(&mut names, &ours, &written);
        assert_eq!(names.get("{x}").map(String::as_str), Some("/{x}"));
    }
}
