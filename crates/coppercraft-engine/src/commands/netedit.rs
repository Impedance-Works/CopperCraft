//! Design > Netlist > Edit Nets and Create Netlist From Connected Copper: add, rename and delete
//! board nets and move pads between them, and give nets to copper drawn without any.

use super::board_mut;
use super::selmore::pieces;
use crate::{Command, Error, Result, params};
use coppercraft_model::geom::Coord;
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, NetId};
use coppercraft_model::rules::query::{names_net, patterns_lost};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub fn all() -> Vec<&'static Command> {
    vec![&EDIT_NETS, &FROM_COPPER]
}

/// The net of an item, a pad's own net first.
pub(super) fn net_of(i: &pcb::Item) -> Option<NetId> {
    match &i.kind {
        pcb::Kind::Pad(p) => p.net.or(i.net),
        _ => i.net,
    }
}

fn set_net(i: &mut pcb::Item, net: Option<NetId>) {
    i.net = net;
    if let pcb::Kind::Pad(p) = &mut i.kind {
        p.net = net;
    }
}

/// The parts' pads by net, as (part, index in its footprint).
pub(super) type PadNets = BTreeMap<NetId, Vec<(Id, usize)>>;

pub(super) fn pad_nets(b: &pcb::Board) -> PadNets {
    let mut out = PadNets::new();
    for c in &b.components {
        for (k, i) in c.footprint.items.iter().enumerate().filter(|(_, i)| matches!(i.kind, pcb::Kind::Pad(_))) {
            if let Some(n) = net_of(i) { out.entry(n).or_default().push((c.id, k)) }
        }
    }
    out
}

/// The same after some parts got new footprints: what is on the board now, and the pads of the
/// parts that are gone.
pub(super) fn repad(b: &pcb::Board, was: &mut PadNets) {
    let now = pad_nets(b);
    let here: BTreeSet<Id> = b.components.iter().map(|c| c.id).collect();
    was.values_mut().for_each(|pads| pads.retain(|(c, _)| !here.contains(c)));
    for (n, pads) in now {
        was.entry(n).or_default().extend(pads);
    }
}

/// The net classes, differential pairs and rules that name a net, as "class Power".
fn constraints_on(b: &pcb::Board, net: &str) -> Vec<String> {
    let classes = b.classes.iter().filter(|c| c.nets.iter().any(|n| n == net)).map(|c| format!("class {}", c.name));
    let pairs = b.pairs.iter().filter(|p| p.positive == net || p.negative == net).map(|p| format!("differential pair {}", p.name));
    let rules = b.rules.iter().filter(|r| names_net(r.scope1(), net) || names_net(r.scope2(), net)).map(|r| format!("rule {}", r.name()));
    classes.chain(pairs).chain(rules).collect()
}

/// What [`follow_pads`] did, and what it left for the user.
pub(super) struct Followed {
    /// For the answer.
    pub copper_moved: Vec<serde_json::Value>,
    /// Old name, new name, and the classes, pairs and rules that took it.
    pub constraints_renamed: Vec<(String, String, Vec<String>)>,
    /// The nets that took over all the pads of another one.
    pub taken_over: BTreeSet<NetId>,
    pub warnings: Vec<String>,
}

/// After an update gave the pads new nets: move the copper of each net whose pads (`was`, before)
/// all went to one other net along with them, and rename the net in the board's classes, pairs
/// and rules when nothing else is on the other net. All nets move at once, so two may swap.
/// Warns of copper and constraints left behind: the pads split between several nets or went to
/// no net, joined a net in use, or went with their parts while other parts took over the net.
pub(super) fn follow_pads(b: &mut pcb::Board, was: &PadNets) -> Followed {
    let copper_net = |i: &pcb::Item| match &i.kind {
        pcb::Kind::Pour(p) => p.net.or(i.net),
        _ => net_of(i),
    };
    let mut copper: BTreeMap<NetId, usize> = BTreeMap::new();
    for n in b.items.iter().chain(&b.shelved).filter_map(|i| copper_net(i)) {
        *copper.entry(n).or_default() += 1;
    }
    let parts: HashMap<Id, &pcb::Component> = b.components.iter().map(|c| (c.id, &**c)).collect();
    let now: BTreeMap<NetId, BTreeSet<Option<NetId>>> = was.iter().map(|(n, pads)| (*n, pads.iter().filter_map(|(c, k)| parts.get(c).map(|c| net_of(&c.footprint.items[*k]))).collect())).collect();
    let name = |n: NetId| b.net_name(n).unwrap_or("?").to_string();
    // The one net all of a net's pads went to.
    let went = |n: NetId| match now.get(&n)?.iter().collect::<Vec<_>>()[..] {
        [Some(m)] if *m != n => Some(*m),
        _ => None,
    };
    let (mut to, mut names) = (BTreeMap::new(), BTreeMap::new());
    let (mut moved, mut renamed, mut warnings) = (vec![], vec![], vec![]);
    for (&n, dests) in now.iter().filter(|(n, d)| !d.iter().eq([&Some(**n)])) {
        let items = copper.get(&n).copied().unwrap_or(0);
        let on = constraints_on(b, &name(n));
        let still = |net: &str| if on.is_empty() { String::new() } else { format!("; {} still name{} {net}: change them if they are meant for the new nets", on.join(", "), if on.len() == 1 { "s" } else { "" }) };
        if let Some(m) = went(n) {
            to.insert(n, m);
            if items > 0 { moved.push(json!({"from": name(n), "to": name(m), "items": items})) }
            for r in &b.rules {
                let mut lost = [r.scope1(), r.scope2()].map(|q| patterns_lost(q, &name(n), &name(m))).concat();
                lost.dedup();
                if !lost.is_empty() {
                    warnings.push(format!("net {} became {}: rule {} does not match it any more, by its pattern {}. If it is meant for {}, change its scope with rules.set", name(n), name(m), r.name(), lost.iter().map(|p| format!("'{p}'")).collect::<Vec<_>>().join(", "), name(m)));
                }
            }
            let alone = !now.get(&m).is_some_and(|d| d.contains(&Some(m))) && now.keys().filter(|k| went(**k) == Some(m)).count() == 1;
            if alone {
                names.insert(name(n), name(m));
                if !on.is_empty() { renamed.push((name(n), name(m), on)) }
            } else if !on.is_empty() {
                warnings.push(format!("the pads of net {} joined those of other nets on {}{}", name(n), name(m), still(&name(n))));
            }
        } else if dests.iter().any(|m| *m != Some(n)) && (items > 0 || !on.is_empty() && !dests.contains(&Some(n))) {
            let all: Vec<String> = dests.iter().map(|d| d.map_or("no net".into(), name)).collect();
            let dest = if dests.len() == 1 { format!("are now on {}", all.join(", ")) } else { format!("are now on several nets ({})", all.join(", ")) };
            let copper = if items > 0 { format!(", so its tracks, vias and pours were left on {}: check them, and put each on its net with pcb.set_net", name(n)) } else { String::new() };
            warnings.push(format!("the pads of net {} {dest}{copper}{}", name(n), still(&name(n))));
        } else if items > 0 && dests.is_empty() && now.values().any(|d| d.contains(&Some(n))) {
            warnings.push(format!("the parts that were on net {} were removed and other parts are on a net of that name now, but the tracks, vias and pours of the removed ones are still there: delete them{}", name(n), still("it")));
        }
    }
    let inside = b.components.iter_mut().filter(|c| c.footprint.items.iter().any(|i| !matches!(i.kind, pcb::Kind::Pad(_)) && i.net.is_some_and(|n| to.contains_key(&n))));
    for i in inside.flat_map(|c| c.footprint.items.iter_mut()).filter(|i| !matches!(i.kind, pcb::Kind::Pad(_))) {
        if let Some(m) = i.net.and_then(|n| to.get(&n)) { i.net = Some(*m) }
    }
    for i in b.items.iter_mut().chain(b.shelved.iter_mut()) {
        let Some(m) = copper_net(i).and_then(|n| to.get(&n)) else { continue };
        set_net(i, Some(*m));
        if let pcb::Kind::Pour(p) = &mut i.kind { p.net = Some(*m) }
    }
    b.rename_constraints(&names);
    Followed { copper_moved: moved, constraints_renamed: renamed, taken_over: to.into_values().collect(), warnings }
}

/// Warnings for the nets that classes, pairs and rules no longer reach, or do not reach yet, after
/// they followed a renamed net: the old name when other pads are on it now, and MID.2 of a new
/// channel when MID became MID.1. `same` gives the new parts (R1.2) drawn as the same part as a
/// renamed one (R1.1). `more` is for a sheet that had several channels already: the parts there
/// before (R1.1, R1.2) and the new ones (R1.3), for what covers a net in every channel but those.
pub(super) fn left_out(b: &pcb::Board, was: &PadNets, did: &Followed, same: &BTreeMap<&str, Vec<&str>>, more: &[(Vec<&str>, Vec<&str>)]) -> Vec<String> {
    if did.constraints_renamed.is_empty() && more.is_empty() { return vec![] }
    let parts: HashMap<&str, Vec<(&str, NetId)>> = b.components.iter().map(|c| (c.designator.as_str(), c.footprint.items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) => Some((p.name.as_str(), net_of(i)?)),
        _ => None,
    }).collect())).collect();
    let pads = |d: &str| parts.get(d).map_or(&[][..], |p| p);
    // The nets new channels have where the first has each net; ones in use before are not theirs.
    let mut twins: BTreeMap<NetId, BTreeSet<NetId>> = BTreeMap::new();
    for (first, new) in same {
        let on = pads(first);
        for (pad, net) in new.iter().flat_map(|d| pads(d)).filter(|(_, n)| !was.contains_key(n)) {
            for (_, m) in on.iter().filter(|(p, m)| p == pad && m != net) { twins.entry(*m).or_default().insert(*net); }
        }
    }
    let mut on_net: BTreeMap<NetId, String> = BTreeMap::new();
    for c in &b.components {
        for (pad, n) in pads(&c.designator) { on_net.entry(*n).or_insert_with(|| coppercraft_drc::names::pad_name(&c.designator, pad)); }
    }
    let mut out = vec![];
    // The ones of `on` that do not reach all of `nets`, and those nets.
    let mut say = |head: &str, on: &[String], covered: &str, nets: Vec<&str>, why: &str, all: &str| {
        let lacks = |net: &str| { let has = constraints_on(b, net); on.iter().filter(|c| !has.contains(c)).map(String::as_str).collect::<Vec<_>>() };
        let nets: Vec<(&str, Vec<&str>)> = nets.into_iter().map(|n| (n, lacks(n))).filter(|(_, l)| !l.is_empty()).collect();
        if nets.is_empty() { return }
        let list: Vec<&str> = on.iter().map(String::as_str).filter(|c| nets.iter().any(|(_, l)| l.contains(c))).collect();
        let names = nets.iter().map(|n| n.0).collect::<Vec<_>>().join(", ");
        let fixes: Vec<String> = [
            ("class ", format!("add {names} to the class with pcb.class.set")),
            ("differential pair ", "make another pair with pcb.diff_pair.set".into()),
            ("rule ", format!("add {names} to the rule's scope with rules.set")),
        ].into_iter().filter(|(k, _)| list.iter().any(|c| c.starts_with(k))).map(|(_, f)| f).collect();
        let (cover, they) = if list.len() == 1 { ("covers", "it is") } else { ("cover", "they are") };
        out.push(format!("{head}: {} {cover} {covered} but not {names}{why}. If {they} meant for {all}, {}", list.join(", "), fixes.join("; ")));
    };
    for (old, new, on) in &did.constraints_renamed {
        let head = format!("net {old} became {new}");
        if let Some(n) = b.net(old) && !did.taken_over.contains(&n) && let Some(pad) = on_net.get(&n) {
            say(&head, on, new, vec![old], &format!(", which {pad} is on now"), "both");
        }
        if let Some(t) = b.net(new).and_then(|n| twins.get(&n)) {
            say(&head, on, new, t.iter().filter_map(|t| b.net_name(*t)).collect(), " of the new channels", "both");
        }
    }
    // By the nets the other channels have there; one net they share (GND) says nothing of a new one.
    let mut missed: BTreeMap<BTreeSet<NetId>, BTreeSet<NetId>> = BTreeMap::new();
    for (before, new) in more {
        for (pad, net) in new.iter().flat_map(|d| pads(d)).filter(|(_, n)| !was.contains_key(n)) {
            let on: BTreeSet<NetId> = before.iter().flat_map(|d| pads(d)).filter(|(p, _)| p == pad).map(|(_, n)| *n).collect();
            if on.len() > 1 { missed.entry(on).or_default().insert(*net); }
        }
    }
    for (on, new) in &missed {
        let nets: Vec<&str> = on.iter().filter_map(|n| b.net_name(*n)).collect();
        let every = nets.iter().map(|n| constraints_on(b, n)).reduce(|a, c| a.into_iter().filter(|x| c.contains(x)).collect()).unwrap_or_default();
        let new: Vec<&str> = new.iter().filter_map(|n| b.net_name(*n)).collect();
        say(&format!("net {} is new", new.join(", ")), &every, &nets.join(", "), new, " of the new channels", "every channel");
    }
    out
}

/// Put a part's pad, written "U1.3", on `net`: every pad of that name, such as the halves of a tab.
fn set_pad_net(b: &mut pcb::Board, pin: &str, net: Option<NetId>) -> Result<()> {
    let (d, n) = pin.rsplit_once('.').ok_or_else(|| Error::Refused(format!("`{pin}` is not a pad: write it as designator.pad, such as U1.3")))?;
    let k = super::channels::part_index(b, d, n)?;
    let named = |i: &pcb::Item| matches!(&i.kind, pcb::Kind::Pad(p) if p.name == n);
    if !b.components[k].footprint.items.iter().any(named) {
        return Err(Error::Refused(format!("{d} has no pad {n}")));
    }
    b.components[k].footprint.items.iter_mut().filter(|i| named(i)).for_each(|i| set_net(i, net));
    Ok(())
}

#[derive(Deserialize)]
struct E {
    #[serde(default)]
    board: usize,
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    rename: BTreeMap<String, String>,
    #[serde(default)]
    pads: BTreeMap<String, Option<String>>,
    #[serde(default)]
    delete: Vec<String>,
}

cmd!(EDIT_NETS, "pcb.design.netlist.edit_nets", "Edit Nets", "Change the board's nets directly: `add` new nets by name, `rename` some ({\"VCC\": \"+3V3\"}; classes, differential pairs and InNet rule scopes follow), move pads with `pads` ({\"R1.1\": \"SENSE\"}, null for no net) and `delete` nets (their copper keeps no net). Done in that order. With none of these it lists the nets and how many pads each has. Update PCB puts pads back on the schematic's nets, so make lasting changes in the schematic.", edits: true,
    example: json!({"board": 0, "add": ["SENSE"], "rename": {"VCC": "+3V3"}, "pads": {"R1.1": "SENSE"}}),
    run: |s, v| {
        let a: E = params("pcb.design.netlist.edit_nets", v)?;
        let b = board_mut(s, a.board)?;
        if a.add.is_empty() && a.rename.is_empty() && a.pads.is_empty() && a.delete.is_empty() {
            let mut count = vec![0usize; b.nets.len()];
            for i in b.components.iter().flat_map(|c| &c.footprint.items).chain(b.items.iter().map(|i| &**i)) {
                if let (pcb::Kind::Pad(_), Some(n)) = (&i.kind, net_of(i)) {
                    count[n.0 as usize] += 1;
                }
            }
            return Ok(json!({"nets": b.nets.iter().zip(count).map(|(n, c)| json!({"name": n.name, "pads": c})).collect::<Vec<_>>()}));
        }
        for n in &a.add {
            if n.trim().is_empty() {
                return Err(Error::Refused("a new net needs a name".into()));
            }
            if b.net(n).is_some() {
                return Err(Error::Refused(format!("the board already has a net {n}")));
            }
            b.nets.push(pcb::Net { name: n.clone() });
        }
        for (old, new) in &a.rename {
            let id = b.net(old).ok_or_else(|| Error::Refused(format!("the board has no net {old} to rename")))?;
            if b.net(new).is_some() {
                return Err(Error::Refused(format!("the board already has a net {new}: to merge {old} into it, move the pads with `pads` and delete {old}")));
            }
            b.nets[id.0 as usize].name = new.clone();
            b.rename_constraints(&BTreeMap::from([(old.clone(), new.clone())]));
        }
        for (pin, net) in &a.pads {
            let id = match net {
                Some(n) => Some(b.net(n).ok_or_else(|| Error::Refused(format!("the board has no net {n} (add it with `add`)")))?),
                None => None,
            };
            set_pad_net(b, pin, id)?;
        }
        if let Some(n) = a.delete.iter().find(|n| b.net(n).is_none()) {
            return Err(Error::Refused(format!("the board has no net {n} to delete")));
        }
        let gone: BTreeSet<String> = a.delete.iter().cloned().collect();
        if !gone.is_empty() { b.remove_nets(&gone) }
        Ok(json!({"nets": b.nets.len(), "added": a.add.len(), "renamed": a.rename.len(), "pads": a.pads.len(), "deleted": gone.len()}))
    });

/// Where a piece of copper lives: a free item, or pad `ii` of component `ci`.
#[derive(Clone, Copy)]
pub(super) enum At {
    Item(usize),
    Pad(usize, usize),
}

/// The copper objects in the order selmore::pieces lists them.
pub(super) fn copper(b: &pcb::Board) -> Vec<At> {
    let mut at = vec![];
    for (k, i) in b.items.iter().enumerate() {
        if matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_) | pcb::Kind::Pad(_)) {
            at.push(At::Item(k));
        }
    }
    for (ci, c) in b.components.iter().enumerate() {
        for (ii, i) in c.footprint.items.iter().enumerate() {
            if matches!(i.kind, pcb::Kind::Pad(_)) {
                at.push(At::Pad(ci, ii));
            }
        }
    }
    at
}

#[derive(Deserialize)]
struct C {
    #[serde(default)]
    board: usize,
}

fn find(up: &mut [usize], mut i: usize) -> usize {
    while up[i] != i {
        up[i] = up[up[i]];
        i = up[i];
    }
    i
}

cmd!(FROM_COPPER, "pcb.design.netlist.create_netlist_from_connected_copper", "Create Netlist From Connected Copper", "Give nets to copper drawn without them, for a board that has no schematic or came in without a netlist. Each group of touching tracks, arcs, vias and pads with no net gets a new net named after its first pad (NetR1_1); copper touching one net's copper joins that net. Returns the `created` nets, how many objects were `joined` to a net, groups that touch two nets (`shorts`, left alone) and groups with no pad (`floating`, left alone).", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: C = params("pcb.design.netlist.create_netlist_from_connected_copper", v)?;
        let b = board_mut(s, a.board)?;
        let ps = pieces(b, a.board);
        let at = copper(b);
        if at.len() != ps.len() {
            return Err(Error::Refused(format!("found {} copper objects but {} pieces: report this as a bug", at.len(), ps.len())));
        }
        // Union the pieces that touch, with a bounding box check first.
        let bx: Vec<[Coord; 4]> = ps.iter().map(|(p, _)| {
            let pts = p.segs.iter().flat_map(|&(a, b)| [a, b]).chain(p.pad.iter().flat_map(|r| [r.min, r.max]));
            let mut r = [Coord::MAX, Coord::MAX, Coord::MIN, Coord::MIN];
            for q in pts {
                r = [r[0].min(q.x), r[1].min(q.y), r[2].max(q.x), r[3].max(q.y)];
            }
            [r[0] - p.half, r[1] - p.half, r[2] + p.half, r[3] + p.half]
        }).collect();
        let n = ps.len();
        let mut up: Vec<usize> = (0..n).collect();
        for i in 0..n {
            for j in i + 1..n {
                let (p, q) = (bx[i], bx[j]);
                if p[0] <= q[2] && q[0] <= p[2] && p[1] <= q[3] && q[1] <= p[3] && ps[i].0.touches(&ps[j].0) {
                    let (x, y) = (find(&mut up, i), find(&mut up, j));
                    if x != y {
                        up[x] = y;
                    }
                }
            }
        }
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for i in 0..n {
            groups.entry(find(&mut up, i)).or_default().push(i);
        }
        let item = |b: &pcb::Board, r: At| -> pcb::Item {
            match r {
                At::Item(k) => (*b.items[k]).clone(),
                At::Pad(ci, ii) => b.components[ci].footprint.items[ii].clone(),
            }
        };
        // Plan with the board read-only, then apply.
        let (mut plan, mut shorts, mut floating) = (vec![], vec![], 0);
        let mut taken: BTreeSet<String> = b.nets.iter().map(|n| n.name.clone()).collect();
        for g in groups.values().filter(|g| g.len() > 1) {
            let nets: BTreeSet<NetId> = g.iter().filter_map(|&i| net_of(&item(b, at[i]))).collect();
            let bare: Vec<At> = g.iter().map(|&i| at[i]).filter(|&r| net_of(&item(b, r)).is_none()).collect();
            match nets.len() {
                0 => {
                    let mut pads: Vec<(String, String)> = g.iter().filter_map(|&i| match (&item(b, at[i]).kind, at[i]) {
                        (pcb::Kind::Pad(p), At::Pad(..)) => Some((ps[i].1.clone(), p.name.clone())),
                        (pcb::Kind::Pad(p), At::Item(_)) => Some((String::new(), p.name.clone())),
                        _ => None,
                    }).collect();
                    pads.sort();
                    let Some((d, p)) = pads.first() else {
                        floating += 1;
                        continue;
                    };
                    let base = if d.is_empty() { format!("Net{p}") } else { format!("Net{d}_{p}") };
                    let mut name = base.clone();
                    let mut k = 1;
                    while taken.contains(&name) {
                        k += 1;
                        name = format!("{base}_{k}");
                    }
                    taken.insert(name.clone());
                    plan.push((bare, Err(name)));
                }
                1 => plan.push((bare, Ok(*nets.first().unwrap()))),
                _ => shorts.push(nets.iter().map(|&x| b.nets[x.0 as usize].name.clone()).collect::<Vec<_>>()),
            }
        }
        let (mut created, mut joined) = (vec![], 0);
        for (bare, net) in plan {
            let id = match net {
                Ok(id) => {
                    joined += bare.len();
                    id
                }
                Err(name) => {
                    b.nets.push(pcb::Net { name: name.clone() });
                    created.push(name);
                    NetId(b.nets.len() as u32 - 1)
                }
            };
            for r in bare {
                match r {
                    At::Item(k) => set_net(&mut b.items[k], Some(id)),
                    At::Pad(ci, ii) => set_net(&mut b.components[ci].footprint.items[ii], Some(id)),
                }
            }
        }
        Ok(json!({"created": created, "joined": joined, "shorts": shorts, "floating": floating}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::pcb;
    use serde_json::json;

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        s
    }

    fn pad(s: &mut Session, x: &str, y: &str, name: &str, net: Option<&str>) {
        let mut p = json!({"at": [x, y], "hole": "0.8mm", "name": name, "size": ["1.6mm", "1.6mm"]});
        if let Some(n) = net {
            p["net"] = json!(n);
        }
        s.run("pcb.place.pad", p).unwrap();
    }

    fn line(s: &mut Session, pts: serde_json::Value) {
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": pts, "width": "0.25mm"})).unwrap();
    }

    fn net_names(s: &Session) -> Vec<String> {
        s.project.boards[0].nets.iter().map(|n| n.name.clone()).collect()
    }

    /// A tab drawn as several pads of one name is one pin: all of it moves.
    #[test]
    fn every_pad_of_a_name_moves() {
        let mut s = board();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let items = &mut s.project.boards[0].components[0].footprint.items;
        let mut half = items.iter().find(|i| matches!(&i.kind, pcb::Kind::Pad(p) if p.name == "1")).unwrap().clone();
        half.id = coppercraft_model::Id(9000);
        items.push(half);
        s.run("pcb.design.netlist.edit_nets", json!({"add": ["TAB"], "pads": {"R1.1": "TAB"}})).unwrap();
        let on = |s: &Session, name: &str| {
            let b = &s.project.boards[0];
            b.components[0].footprint.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Pad(p) if p.name == name)).map(|i| super::net_of(i).and_then(|n| b.net_name(n)).map(str::to_string)).collect::<Vec<_>>()
        };
        assert_eq!(on(&s, "1"), [Some("TAB".to_string()), Some("TAB".to_string())]);
        assert!(on(&s, "2").iter().all(|n| n.as_deref() != Some("TAB")));
        s.run("pcb.design.netlist.edit_nets", json!({"pads": {"R1.1": null}})).unwrap();
        assert_eq!(on(&s, "1"), [None, None]);
        assert!(s.run("pcb.design.netlist.edit_nets", json!({"pads": {"R1.9": "TAB"}})).unwrap_err().to_string().contains("no pad 9"));
    }

    #[test]
    fn connected_copper_gets_new_and_joined_nets() {
        let mut s = board();
        // Two bare pads joined by a bare track: a new net named after the first pad.
        pad(&mut s, "5mm", "5mm", "TP1", None);
        pad(&mut s, "25mm", "5mm", "TP2", None);
        line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]));
        // A bare track touching a pad on N joins N.
        pad(&mut s, "5mm", "20mm", "TP3", Some("N"));
        line(&mut s, json!([["5mm", "20mm"], ["15mm", "20mm"]]));
        // A track touching nothing stays bare.
        line(&mut s, json!([["30mm", "40mm"], ["40mm", "40mm"]]));
        line(&mut s, json!([["40mm", "40mm"], ["40mm", "45mm"]]));
        let r = s.run("pcb.design.netlist.create_netlist_from_connected_copper", json!({})).unwrap();
        assert_eq!(r["created"], json!(["NetTP1"]), "{r}");
        assert_eq!(r["joined"], 1, "{r}");
        assert_eq!(r["floating"], 1, "{r}");
        let b = &s.project.boards[0];
        let n = b.net("N").unwrap();
        assert_eq!(b.items.iter().filter(|i| super::net_of(i) == Some(n)).count(), 2);
        let again = s.run("pcb.design.netlist.create_netlist_from_connected_copper", json!({})).unwrap();
        assert_eq!(again["created"].as_array().unwrap().len() + again["joined"].as_u64().unwrap() as usize, 0, "{again}");
    }

    #[test]
    fn edit_nets_adds_renames_moves_and_deletes() {
        let mut s = board();
        pad(&mut s, "5mm", "5mm", "TP1", Some("A"));
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "5mm"], ["15mm", "5mm"]], "width": "0.25mm", "net": "B"})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["30mm", "30mm"], "designator": "R1"})).unwrap();
        s.run("pcb.class.set", json!({"name": "Power", "nets": ["A"]})).unwrap();
        s.run("pcb.design.netlist.edit_nets", json!({"add": ["SENSE"], "rename": {"A": "VIN"}, "pads": {"R1.1": "SENSE"}})).unwrap();
        let b = &s.project.boards[0];
        assert!(net_names(&s).contains(&"VIN".to_string()) && !net_names(&s).contains(&"A".to_string()));
        assert_eq!(b.classes[0].nets, vec!["VIN".to_string()]);
        let sense = b.net("SENSE").unwrap();
        assert!(b.components[0].footprint.items.iter().any(|i| super::net_of(i) == Some(sense)));
        // Deleting B leaves its track bare and the other ids still pointing at their nets.
        s.run("pcb.design.netlist.edit_nets", json!({"delete": ["B"]})).unwrap();
        let b = &s.project.boards[0];
        assert!(b.net("B").is_none());
        let sense = b.net("SENSE").unwrap();
        assert!(b.components[0].footprint.items.iter().any(|i| super::net_of(i) == Some(sense)));
        assert!(b.items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Track { .. })).all(|i| i.net.is_none()));
        let vin = b.net("VIN").unwrap();
        assert!(b.items.iter().any(|i| super::net_of(i) == Some(vin)));
        let list = s.run("pcb.design.netlist.edit_nets", json!({})).unwrap();
        assert!(list["nets"].as_array().unwrap().iter().any(|n| n["name"] == "VIN" && n["pads"] == 1), "{list}");
        assert!(s.run("pcb.design.netlist.edit_nets", json!({"rename": {"VIN": "SENSE"}})).unwrap_err().to_string().contains("already has"));
        assert!(s.run("pcb.design.netlist.edit_nets", json!({"pads": {"R1.9": "VIN"}})).unwrap_err().to_string().contains("no pad 9"));
    }
}
