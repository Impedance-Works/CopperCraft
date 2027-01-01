//! Parts and power symbols: KiCad's symbols, with their fields and what each use of their sheet
//! calls them.

use super::nodes::{Page, effects, property, yes_no};
use crate::labels::escaped;
use crate::sch::{orientation, part_fields, power_field};
use crate::sexpr::{Edits, Node, Ref, node};
use crate::symbols::{justify_str, power_points_down};
use crate::util::norm_angle;
use coppercraft_model::geom::{Placement, Point};
use coppercraft_model::params::ParamText;
use coppercraft_model::pcb::TextFont;
use coppercraft_model::sch::{Component, LabelPlace, PartType, PowerPort};
use crate::save::merge::{merge, place, with};
use std::collections::HashSet;

/// A use of a sheet: its path, and what the part is called there and which unit it is.
pub(super) type Named = (String, String, u32);

/// Give the setting `name` of `n` the value `v`.
pub(super) fn set<'a>(e: &mut Edits<'a>, n: Ref<'a>, name: &str, v: &str) {
    match n.find(name).map(|c| c.arg(0)) {
        Some(Some(old)) => e.replace(old, &Node::Atom(v.into())),
        Some(None) => e.replace(n.find(name).unwrap_or(n), &node(name).atom(v)),
        None => e.append(n, &node(name).atom(v)),
    }
}

/// Hide the field `p` or show it.
pub(super) fn hide<'a>(e: &mut Edits<'a>, p: Ref<'a>, on: bool) {
    let word = |c: &Ref| c.raw() == "hide";
    let holder = [Some(p), p.find("effects")].into_iter().flatten().find(|h| h.find("hide").is_some() || h.children().skip(1).any(|c| word(&c)));
    match holder {
        Some(h) if h.find("hide").is_some() => set(e, h, "hide", yes_no(on)),
        Some(h) if !on => h.children().skip(1).filter(word).for_each(|c| e.remove(c)),
        None if on => set(e, p, "hide", "yes"),
        _ => {}
    }
}

/// The property `name` of `n`.
pub(super) fn field<'a>(n: Ref<'a>, name: &str) -> Option<Ref<'a>> {
    n.find_all("property").find(|p| p.word(0) == name)
}

/// Give the property `p` the value `v`.
pub(super) fn value<'a>(e: &mut Edits<'a>, p: Ref<'a>, v: &str) {
    if let Some(old) = p.arg(1) {
        e.replace(old, &Node::Str(v.into()));
    }
}

/// Whether KiCad has a part of this type in its bill of materials, and on its board.
fn built(kind: PartType) -> (bool, bool) {
    (kind.in_bom(), kind.on_board())
}

fn look(t: &ParamText) -> Node {
    effects(t.size, &TextFont::Stroke, None, justify_str(t.justify))
}

fn shown<'c>(c: &'c Component, name: &str) -> Option<&'c ParamText> {
    c.shown.iter().flatten().find(|t| t.name.trim() == if name == "Reference" { "Designator" } else { name })
}

/// Turn and move a symbol to `now`, in the form KiCad has it where it is not turned.
fn stand<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: &Placement, now: &Placement, pg: Page) {
    let Some(at) = n.find("at") else { return };
    let to = super::nanometres(pg.p(now.at));
    if (was.rotation, was.mirror) == (now.rotation, now.mirror) {
        return place(e, at, to, at.num(2).unwrap_or(0.0));
    }
    let (turn, mirror) = orientation(now.mirror, now.rotation);
    if at.arg(2).is_some() { place(e, at, to, turn) } else { e.replace(at, &pg.at(now.at, turn)) }
    match (n.find("mirror"), mirror) {
        (Some(old), None) => e.remove(old),
        (Some(old), Some(m)) => e.replace(old, &node("mirror").atom(m)),
        (None, Some(m)) => e.insert_after(at, &node("mirror").atom(m)),
        (None, None) => {}
    }
}

/// Move the fields of a symbol that is moved as a whole.
fn carry<'a>(e: &mut Edits<'a>, p: Ref<'a>, was: &Placement, now: &Placement, pg: Page) {
    if let Some(at) = p.find("at") {
        let old = pg.ours((at.nm(0).unwrap_or(0), at.nm(1).unwrap_or(0)));
        place(e, at, super::nanometres(pg.p(now.apply(was.unapply(old)))), at.num(2).unwrap_or(0.0));
    }
}

/// The fields of `c` that are its parameters, with KiCad's names.
fn fields(c: &Component) -> Vec<(&str, &str)> {
    let mut seen = HashSet::new();
    c.params.iter().map(|p| (p.name.trim(), p.value.as_str())).filter(|(n, _)| !n.is_empty() && !n.starts_with('_') && !matches!(*n, "Reference" | "Designator" | "Footprint" | "Description") && seen.insert(n.to_string())).collect()
}

/// Write the fields of a symbol.
fn write_fields<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: &Component, now: &Component, footprint: &str, pg: Page) {
    let moved = was.placement != now.placement;
    let (before, after) = (fields(was), fields(now));
    let mut last = n.find("uuid").unwrap_or(n);
    let mut has: HashSet<String> = HashSet::new();
    for p in n.find_all("property") {
        last = p;
        // Names are read without the spaces around them, and the first field of a name counts.
        let name = p.word(0).trim().to_string();
        if !has.insert(name.clone()) {
            if moved { carry(e, p, &was.placement, &now.placement, pg) }
            continue;
        }
        let old = before.iter().find(|f| f.0 == name).map(|f| f.1);
        let new = after.iter().find(|f| f.0 == name).map(|f| f.1);
        match name.as_str() {
            "Reference" => if was.designator != now.designator { value(e, p, &now.designator) },
            "Footprint" => if was.footprints != now.footprints { value(e, p, footprint) },
            "Description" => if was.description != now.description { value(e, p, &now.description) },
            _ => match (old, new) {
                (Some(a), Some(b)) if a != b => value(e, p, b),
                (None, Some(b)) => value(e, p, b),
                (Some(_), None) if matches!(name.as_str(), "Value" | "Datasheet") => value(e, p, ""),
                (Some(_), None) => { e.remove(p); continue; }
                _ => {}
            },
        }
        let (a, b) = (shown(was, &name), shown(now, &name));
        if a == b || now.shown.is_none() || name == "Footprint" {
            if moved { carry(e, p, &was.placement, &now.placement, pg) }
            continue;
        }
        let Some(b) = b else {
            hide(e, p, true);
            if moved { carry(e, p, &was.placement, &now.placement, pg) }
            continue;
        };
        if let Some(at) = p.find("at") {
            place(e, at, super::nanometres(pg.p(now.placement.apply(b.at))), b.angle);
        }
        if a.is_none() { hide(e, p, false) }
        if a.is_none_or(|a| a.show_name != b.show_name) && (b.show_name || p.find("show_name").is_some()) { set(e, p, "show_name", yes_no(b.show_name)) }
        if let Some(l) = p.find("effects") {
            let usual = effects(0, &TextFont::Stroke, None, "");
            merge(e, l, &a.map_or(usual, look), &look(b));
        }
    }
    let text = |name: &str| after.iter().find(|f| f.0 == name).map(|f| f.1);
    let mut extra: Vec<(&str, &str)> = after.iter().copied().filter(|f| !has.contains(f.0) && !f.1.is_empty()).collect();
    extra.extend([("Footprint", footprint), ("Description", &now.description)].into_iter().filter(|f| !has.contains(f.0) && !f.1.is_empty() && text(f.0).is_none()));
    for (name, v) in extra {
        let at = |p: Point, turn: f64| pg.at(p, turn);
        let new = match shown(now, name) {
            Some(t) => {
                let p = property(name, v, at(now.placement.apply(t.at), t.angle), false, look(t));
                if t.show_name { p.child(node("show_name").atom("yes")) } else { p }
            }
            None => property(name, v, at(now.placement.at, 0.0), true, effects(0, &TextFont::Stroke, None, "")),
        };
        e.insert_after(last, &new);
    }
}

/// Write what the uses of the sheet call the symbol, where that is not what `was` says.
pub(super) fn name<'a>(e: &mut Edits<'a>, n: Ref<'a>, project: &str, was: &[Named], now: &[Named]) {
    let changed: Vec<&Named> = now.iter().filter(|x| !was.contains(x)).collect();
    if changed.is_empty() {
        return;
    }
    let all = n.find("instances");
    let projects: Vec<Ref> = all.map(|i| i.find_all("project").collect()).unwrap_or_default();
    let own = projects.iter().position(|p| p.word(0) == project);
    let holds = |p: &Ref| p.find_all("path").any(|p| changed.iter().any(|c| p.word(0) == c.0));
    // A project copied from another has the other's names too, which stay. KiCad takes the last that it finds.
    let Some(mine) = own.filter(|i| !projects[i + 1..].iter().any(holds)) else {
        let mut new = own.map_or(node("project").str(project), |i| projects[i].to_node());
        changed.iter().for_each(|c| new = renamed(std::mem::replace(&mut new, Node::List(vec![])), c));
        if let Some(i) = own { e.remove(projects[i]) }
        return match all {
            Some(i) => e.append(i, &new),
            None => e.append(n, &node("instances").child(new)),
        };
    };
    for (path, designator, unit) in changed {
        match projects[mine].find_all("path").find(|p| p.word(0) == path.as_str()) {
            Some(old) => {
                match old.find("reference").and_then(|r| r.arg(0)) {
                    Some(r) => e.replace(r, &Node::Str(designator.clone())),
                    None => e.append(old, &node("reference").str(designator)),
                }
                set(e, old, "unit", &unit.to_string());
            }
            None => e.append(projects[mine], &path_node(path, designator, *unit)),
        }
    }
}

/// The names of a `project` with this one.
fn renamed(project: Node, (path, designator, unit): &Named) -> Node {
    let Node::List(mut v) = project else { return project };
    match v.iter_mut().find(|p| p.head() == Some("path") && p.arg(0) == Some(path)) {
        Some(p) => *p = with(with(p.clone(), node("reference").str(designator)), node("unit").int((*unit).into())),
        None => v.push(path_node(path, designator, *unit)),
    }
    Node::List(v)
}

fn path_node(path: &str, designator: &str, unit: u32) -> Node {
    node("path").str(path).child(node("reference").str(designator)).child(node("unit").int(unit.into()))
}

/// The path node of one use of a sheet, with the variant nodes of `vars`.
fn path_vars(path: &str, designator: &str, unit: u32, vars: &[Node]) -> Node {
    path_node(path, designator, unit).children(vars.iter().cloned())
}

/// The variant nodes of a use: by its path as the design was read, and by its designator now.
pub(super) type Vars<'v> = [&'v dyn Fn(&str) -> Vec<Node>; 2];

/// The `project` node of `existing`, with the names and variants of `named` and the other uses kept.
fn project_node(existing: Option<&Node>, project: &str, named: &[Named], variants: &[String], [was, vars]: Vars) -> Node {
    let mut out = node("project").str(project);
    let mut put = HashSet::new();
    if let Some(Node::List(items)) = existing {
        for c in items.iter().skip(2) {
            let at = if c.head() == Some("path") {
                c.arg(0).and_then(|p| named.iter().find(|x| x.0.as_str() == p)).map(|x| (x.0.as_str(), x.1.as_str(), x.2))
            } else { None };
            match at {
                Some((path, d, u)) if put.insert(path.to_string()) => {
                    let old: Vec<Node> = c.find_all("variant").cloned().collect();
                    let merged = crate::vars::merge(&old, &was(path), &vars(d), variants);
                    out = out.child(path_node(path, d, u).children(merged));
                }
                _ => out = out.child(c.clone()),
            }
        }
    }
    for (path, d, u) in named {
        if put.insert(path.clone()) {
            out = out.child(path_vars(path, d, *u, &crate::vars::merge(&[], &was(path), &vars(d), variants)));
        }
    }
    out
}

/// Write the names and variant nodes of the uses `named` on symbol `n`, keeping another project's
/// instances. Writes nothing when they are already that.
pub(super) fn with_variants<'a>(e: &mut Edits<'a>, n: Ref<'a>, project: &str, named: &[Named], variants: &[String], vars: Vars) {
    let all = n.find("instances");
    let existing: Vec<(bool, Node)> = all.map(|i| i.find_all("project").map(|p| (p.word(0) == project, p.to_node())).collect()).unwrap_or_default();
    let mine = existing.iter().position(|(is, _)| *is);
    let conflict = mine.is_some_and(|i| existing[i + 1..].iter().any(|(_, node)| node.find_all("path").any(|p| named.iter().any(|x| p.arg(0) == Some(x.0.as_str())))));
    let own = project_node(mine.map(|i| &existing[i].1), project, named, variants, vars);
    let mut want = node("instances");
    let mut placed = false;
    for (k, (is, node)) in existing.iter().enumerate() {
        match (*is, mine == Some(k) && !conflict) {
            (true, true) => {
                want = want.child(own.clone());
                placed = true;
            }
            (true, false) => {}
            (false, _) => want = want.child(node.clone()),
        }
    }
    if !placed {
        want = want.child(own);
    }
    if all.is_some_and(|i| i.to_node() == want) {
        return;
    }
    match all {
        Some(i) => e.replace(i, &want),
        None => e.append(n, &want),
    }
}

/// A symbol of a library: its name with the library's, and the drawing's own name in the sheet where
/// that is another.
pub(super) struct Library {
    pub id: String,
    pub name: Option<String>,
}

/// What a part is made of besides itself.
pub(super) struct Around<'a> {
    pub page: Page,
    /// Its footprint with the name of its library.
    pub footprint: String,
    /// Whether it is left out of every build, as it was and as it is.
    pub off: [bool; 2],
    /// The drawing to give it, when that is another one than KiCad has.
    pub library: Option<Library>,
    pub project: &'a str,
}

/// Write a changed part.
pub(super) fn edit<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: &Component, now: &Component, x: &Around, ids: &mut dyn FnMut(Node) -> Node) {
    if was.placement != now.placement {
        stand(e, n, &was.placement, &now.placement, x.page);
    }
    write_fields(e, n, was, now, &x.footprint, x.page);
    if was.part != now.part { set(e, n, "unit", &now.part.to_string()) }
    let (a, b) = (built(was.attrs.kind), built(now.attrs.kind));
    if a.0 != b.0 { set(e, n, "in_bom", yes_no(b.0)) }
    if a.1 != b.1 { set(e, n, "on_board", yes_no(b.1)) }
    if x.off[0] != x.off[1] { set(e, n, "dnp", yes_no(x.off[1])) }
    if was.attrs.locked != now.attrs.locked { set(e, n, "locked", yes_no(now.attrs.locked)) }
    let Some(l) = &x.library else { return };
    if let Some(id) = n.find("lib_id").and_then(|i| i.arg(0)) { e.replace(id, &Node::Str(l.id.clone())) }
    match (n.find("lib_name"), &l.name) {
        (Some(old), Some(name)) => e.replace(old, &node("lib_name").str(name)),
        (Some(old), None) => e.remove(old),
        (None, Some(name)) => if let Some(id) = n.find("lib_id") { e.insert_after(id, &node("lib_name").str(name)) },
        (None, None) => {}
    }
    let numbers = pins(now);
    let old: Vec<Ref> = n.find_all("pin").collect();
    old.iter().filter(|p| !numbers.contains(&&*p.word(0))).for_each(|p| e.remove(*p));
    for number in numbers.iter().filter(|k| !old.iter().any(|p| p.word(0) == **k)) {
        let new = ids(node("pin").str(number));
        e.append(n, &new);
    }
}

/// The pins of the unit that `c` is.
fn pins(c: &Component) -> Vec<&str> {
    let mut seen = HashSet::new();
    c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part.max(1)).map(|p| p.number.as_str()).filter(|n| seen.insert(*n)).collect()
}

fn head(id: &str, at: &Placement, unit: u32, flags: [bool; 3], uuid: &str, pg: Page) -> Node {
    let (turn, mirror) = orientation(at.mirror, at.rotation);
    node("symbol").child(node("lib_id").str(id)).child(pg.at(at.at, turn)).children(mirror.map(|m| node("mirror").atom(m)))
        .child(node("unit").int(unit.into())).child(node("exclude_from_sim").atom("no"))
        .child(node("in_bom").atom(yes_no(flags[0]))).child(node("on_board").atom(yes_no(flags[1]))).child(node("dnp").atom(yes_no(flags[2])))
        .child(node("uuid").str(uuid))
}

fn instances(project: &str, named: &[Named], vars: &dyn Fn(&str) -> Vec<Node>) -> Node {
    node("instances").child(node("project").str(project).children(named.iter().map(|(p, d, u)| path_vars(p, d, *u, &vars(d)))))
}

/// A part KiCad does not have yet. `labels` is where the sheet shows its designator and value.
pub(super) fn new(c: &Component, x: &Around, uuid: &str, named: &[Named], vars: &dyn Fn(&str) -> Vec<Node>, labels: (LabelPlace, Option<LabelPlace>), ids: &mut dyn FnMut(Node) -> Node) -> Node {
    let pg = x.page;
    let (bom, board) = built(c.attrs.kind);
    let library = x.library.as_ref();
    let mut n = head(library.map_or("", |l| &l.id), &c.placement, c.part.max(1), [bom, board, x.off[1]], uuid, pg);
    if let (Node::List(v), Some(name)) = (&mut n, library.and_then(|l| l.name.as_ref())) {
        v.insert(1, node("lib_name").str(name));
    }
    let named_value = |name: &str| fields(c).into_iter().find(|f| f.0 == name).map(|f| f.1.to_string());
    let text = named_value("Value").or_else(|| named_value("Comment")).unwrap_or_else(|| c.lib_ref.clone());
    let (reference, comment) = part_fields(c, &text, labels);
    let usual = || effects(0, &TextFont::Stroke, None, "");
    let put = |name: &str, v: &str| {
        if c.shown.is_some() {
            return match shown(c, name) {
                Some(t) => {
                    let p = property(name, v, pg.at(c.placement.apply(t.at), t.angle), false, look(t));
                    if t.show_name { p.child(node("show_name").atom("yes")) } else { p }
                }
                None => property(name, v, pg.at(c.placement.at, 0.0), true, usual()),
            };
        }
        let place = match (&reference, &comment) {
            (Some(f), _) if name == "Reference" => Some(f),
            (_, Some((n, _, f))) if n == name => Some(f),
            _ => None,
        };
        match place {
            Some(f) => property(name, v, pg.at(f.at, f.angle), false, crate::util::effects(f.size, Some(&f.justify), false)),
            None => property(name, v, pg.at(c.placement.at, 0.0), true, usual()),
        }
    };
    let designator = named.first().map_or(&c.designator, |x| &x.1);
    n = n.child(put("Reference", designator)).child(put("Value", &text)).child(put("Footprint", &x.footprint))
        .child(put("Datasheet", &named_value("Datasheet").unwrap_or_default())).child(put("Description", &c.description));
    n = n.children(fields(c).into_iter().filter(|f| !matches!(f.0, "Value" | "Datasheet")).map(|(name, v)| put(name, v)));
    n = n.children(pins(c).into_iter().map(|p| ids(node("pin").str(p))));
    if c.attrs.locked { n = n.child(node("locked").atom("yes")) }
    n.child(instances(x.project, named, vars))
}

/// Write a changed power symbol. `hot` is its place in the symbol's own frame.
pub(super) fn edit_power<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: &PowerPort, now: &PowerPort, pg: Page) {
    let stands = crate::project::placement(&n.to_node(), n.find("at").map_or(Point::ZERO, |a| pg.ours((a.nm(0).unwrap_or(0), a.nm(1).unwrap_or(0)))));
    let hot = stands.unapply(was.at);
    let mut to = Placement { at: Point::ZERO, rotation: (stands.rotation + now.angle - was.angle).rem_euclid(360.0), ..stands };
    to.at = now.at - to.apply(hot);
    if to != stands {
        stand(e, n, &stands, &to, pg);
        n.find_all("property").for_each(|p| carry(e, p, &stands, &to, pg));
    }
    if let Some(p) = field(n, "Value") {
        if was.net != now.net { value(e, p, &escaped(&now.net)) }
        if was.show_net != now.show_net { hide(e, p, !now.show_net) }
    }
}

/// A new power symbol.
pub(super) fn new_power(p: &PowerPort, x: &Around, uuid: &str, named: &[Named], ids: &mut dyn FnMut(Node) -> Node) -> Node {
    let pg = x.page;
    let turn = norm_angle(p.angle - if power_points_down(p.style) { 270.0 } else { 90.0 });
    let n = head(x.library.as_ref().map_or("", |l| &l.id), &Placement { at: p.at, rotation: turn, mirror: false }, 1, [false, false, false], uuid, pg);
    let hidden = |name: &str, v: &str| property(name, v, pg.at(p.at, 0.0), true, effects(0, &TextFont::Stroke, None, ""));
    let f = power_field(p, turn);
    n.child(hidden("Reference", named.first().map_or("#PWR", |x| &x.1)))
        .child(property("Value", &escaped(&p.net), pg.at(f.at, f.angle), !p.show_net, crate::util::effects(f.size, Some(&f.justify), false)))
        .child(hidden("Footprint", "")).child(hidden("Datasheet", "")).child(hidden("Description", ""))
        .child(ids(node("pin").str("1"))).child(instances(x.project, named, &|_| vec![]))
}
