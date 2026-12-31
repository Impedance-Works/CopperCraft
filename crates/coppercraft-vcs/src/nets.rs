//! Merging the nets of a board. A `.ccpcb` numbers its nets by their place in the file and every
//! track and pad says its net by that number, so two branches that each add or delete a net give
//! one number to different nets. Before the lines are merged, all three files are renumbered into
//! one list of nets matched by name.

use coppercraft_model::Id;
use coppercraft_model::file::{read_board, write_board};
use coppercraft_model::pcb::{Board, Item, Kind, Net, NetId};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The three files with one numbering of the nets, and without their net lines.
pub(super) struct Shared {
    pub base: String,
    pub ours: String,
    pub theirs: String,
    /// The merged net lines, with markers around a net both sides renamed.
    pub lines: String,
    pub conflicts: Vec<String>,
    /// Nets one side deleted: they stay only if the merged board still has something on them.
    dropped: BTreeSet<u32>,
}

/// `None` when the files are not boards, or a board nobody can read whose nets are the same in
/// all three. An unreadable one with other nets cannot be merged: the error says why.
pub(super) fn share(base: &str, ours: &str, theirs: &str, prefer: Option<&str>) -> Result<Option<Shared>, String> {
    if ![ours, theirs].iter().all(|t| t.lines().find(|l| !l.trim().is_empty()).is_some_and(|l| l.contains("\"format\":\"ccpcb "))) {
        return Ok(None);
    }
    let (mut o, mut a, mut b) = match (read_board(base), read_board(ours), read_board(theirs)) {
        (Ok(o), Ok(a), Ok(b)) => (o, a, b),
        (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => {
            let nets = |t: &str| t.lines().filter(|l| l.starts_with("{\"net\":")).map(str::to_string).collect::<Vec<_>>();
            return if nets(ours) == nets(theirs) && nets(ours) == nets(base) { Ok(None) } else { Err(e.to_string()) };
        }
    };
    let was = [&o, &a, &b].map(names);

    let clashes = one_name_each([&mut o, &mut a, &mut b], prefer);

    // One list: the base's nets in their order, then ours, then theirs. Two nets of one board
    // that had the same name before stay two.
    let keys = |b: &Board, was: &[String]| -> Vec<(String, usize)> {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        b.nets.iter().zip(was).map(|(n, was)| {
            let nth = seen.entry(was).or_default();
            *nth += 1;
            (n.name.clone(), *nth - 1)
        }).collect()
    };
    let [ko, ka, kb] = [keys(&o, &was[0]), keys(&a, &was[1]), keys(&b, &was[2])];
    let mut at: HashMap<&(String, usize), u32> = HashMap::new();
    let mut all: Vec<&(String, usize)> = vec![];
    for k in ko.iter().chain(&ka).chain(&kb) {
        at.entry(k).or_insert_with(|| {
            all.push(k);
            all.len() as u32 - 1
        });
    }
    let (has_a, has_b): (BTreeSet<_>, BTreeSet<_>) = (ka.iter().collect(), kb.iter().collect());
    let dropped = ko.iter().filter(|k| !has_a.contains(k) || !has_b.contains(k)).map(|k| at[k]).collect();
    let mut texts = vec![];
    for (board, keys) in [(&mut o, &ko), (&mut a, &ka), (&mut b, &kb)] {
        board.each_net(|n| *n = n.and_then(|n| keys.get(n.0 as usize)).map(|k| NetId(at[k])));
        board.nets.clear();
        texts.push(write_board(board).map_err(|e| e.to_string())?);
    }
    let line = |name: &str| serde_json::to_string(&serde_json::json!({"net": Net { name: name.into() }})).map(|l| l + "\n").map_err(|e| e.to_string());
    let (mut lines, mut conflicts) = (String::new(), vec![]);
    for (name, nth) in &all {
        match clashes.get(name).filter(|_| *nth == 0) {
            Some((x, ya, yb)) => {
                conflicts.push(format!("net {x} was renamed {ya} on our side and {yb} on theirs"));
                lines += &format!("<<<<<<< ours\n{}=======\n{}>>>>>>> theirs\n", line(ya)?, line(yb)?);
            }
            None => lines += &line(name)?,
        }
    }
    let theirs = texts.pop().unwrap_or_default();
    let ours = texts.pop().unwrap_or_default();
    let base = texts.pop().unwrap_or_default();
    Ok(Some(Shared { base, ours, theirs, lines, conflicts, dropped }))
}

impl Shared {
    /// The cleanly merged text without the nets a side deleted that nothing is on any more.
    pub fn settle(&self, text: String) -> String {
        if self.dropped.is_empty() {
            return text;
        }
        let Ok(mut b) = read_board(&text) else { return text };
        let mut used = BTreeSet::new();
        b.each_net(|n| used.extend(n.map(|n| n.0)));
        let gone = |i: u32| self.dropped.contains(&i) && !used.contains(&i);
        let mut k = 0;
        let to: Vec<u32> = (0..b.nets.len() as u32).map(|i| { let at = k; k += u32::from(!gone(i)); at }).collect();
        let mut i = 0;
        b.nets.retain(|_| { i += 1; !gone(i - 1) });
        b.each_net(|n| *n = n.and_then(|n| to.get(n.0 as usize)).map(|n| NetId(*n)));
        write_board(&b).unwrap_or(text)
    }
}

/// A net renamed on one side is renamed on the other and in the base, with the classes, pairs and
/// rules that name it, so it is the same net in all three. When both sides renamed it differently
/// and nothing is preferred, the classes, pairs and rules keep the name each side has, so resolving
/// the net to one side settles them with it. Returns those that both sides renamed, by the name
/// they have then: what each was called in the base, on our side and on theirs.
pub fn one_name_each([o, a, b]: [&mut Board; 3], prefer: Option<&str>) -> BTreeMap<String, (String, String, String)> {
    let (ra, rb) = (renames(o, a), renames(o, b));
    let mut clashes: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    let (mut to_o, mut to_a, mut to_b) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    let (mut co, mut ca, mut cb) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    for x in ra.keys().chain(rb.keys()) {
        let (ya, yb) = (ra.get(x), rb.get(x));
        let (y, clashing) = match (ya, yb) {
            (Some(ya), Some(yb)) if ya != yb => {
                let y = if prefer == Some("theirs") { yb } else { ya };
                if prefer.is_none() {
                    clashes.insert(y.clone(), (x.clone(), ya.clone(), yb.clone()));
                }
                (y, prefer.is_none())
            }
            (Some(y), _) | (_, Some(y)) => (y, false),
            _ => continue,
        };
        for (map, name) in [(&mut to_o, x), (&mut to_a, ya.unwrap_or(x)), (&mut to_b, yb.unwrap_or(x))] {
            map.insert(name.clone(), y.clone());
        }
        if !clashing {
            for (map, name) in [(&mut co, x), (&mut ca, ya.unwrap_or(x)), (&mut cb, yb.unwrap_or(x))] {
                map.insert(name.clone(), y.clone());
            }
        }
    }
    for (board, to, constraints) in [(o, &mut to_o, &mut co), (a, &mut to_a, &mut ca), (b, &mut to_b, &mut cb)] {
        to.retain(|x, y| x != y);
        constraints.retain(|x, y| x != y);
        rename(board, to, constraints);
    }
    clashes
}

fn names(b: &Board) -> Vec<String> {
    b.nets.iter().map(|n| n.name.clone()).collect()
}

fn rename(b: &mut Board, to: &BTreeMap<String, String>, constraints: &BTreeMap<String, String>) {
    if to.is_empty() {
        return;
    }
    for n in &mut b.nets {
        if let Some(new) = to.get(&n.name) {
            n.name = new.clone();
        }
    }
    b.rename_constraints(constraints);
}

/// The net of each thing on a board, by the object's id and, for a part, the pad's name.
fn ends(b: &Board) -> BTreeMap<(Id, String), Option<NetId>> {
    let net = |i: &Item| match &i.kind {
        Kind::Pad(p) => p.net.or(i.net),
        Kind::Pour(p) => p.net.or(i.net),
        _ => i.net,
    };
    let pads = b.components.iter().flat_map(|c| c.footprint.items.iter().filter_map(move |i| if let Kind::Pad(p) = &i.kind { Some(((c.id, p.name.clone()), net(i))) } else { None }));
    b.items.iter().chain(&b.shelved).map(|i| ((i.id, String::new()), net(i))).chain(pads).collect()
}

/// The nets `side` gave another name (old to new). The file does not say so, but the objects do:
/// everything that was on the net and is still there is now on one net the base did not have, and
/// nothing is left on the old name. Without such an object it is one net deleted and one added.
pub(super) fn renames(base: &Board, side: &Board) -> BTreeMap<String, String> {
    let (was, now) = (ends(base), ends(side));
    let mut went: BTreeMap<NetId, BTreeSet<Option<NetId>>> = BTreeMap::new();
    for (end, net) in &was {
        if let (Some(net), Some(to)) = (net, now.get(end)) {
            went.entry(*net).or_default().insert(*to);
        }
    }
    let used: BTreeSet<&str> = now.values().flatten().filter_map(|n| side.net_name(*n)).collect();
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for (net, to) in went {
        let to: Vec<_> = to.into_iter().collect();
        if let ([Some(to)], Some(old)) = (&to[..], base.net_name(net))
            && let Some(new) = side.net_name(*to)
            && base.net(new).is_none()
            && !used.contains(old)
        {
            out.insert(old.to_string(), new.to_string());
        }
    }
    // Two nets joined into a new one are not one net with a new name.
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    out.values().for_each(|n| *count.entry(n.clone()).or_default() += 1);
    out.retain(|_, n| count[n] == 1);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::{merge, merge_prefer};
    use coppercraft_model::geom::pt;
    use coppercraft_model::pcb::{DiffPair, Layer, NetClass, Rule, RuleKind};

    fn board(nets: &[&str], tracks: &[(u64, &str)]) -> Board {
        let mut b = Board { id: Id(1), name: "B".into(), nets: nets.iter().map(|n| Net { name: n.to_string() }).collect(), ..Default::default() };
        for &(id, net) in tracks {
            let net = Some(b.net(net).unwrap());
            b.items.push(Item { id: Id(id), origin: None, net, kind: Kind::Track { layer: Layer::Copper(0), a: pt(id as i64, 0), b: pt(id as i64, 1000), width: 100 } }.into());
        }
        b
    }

    fn text(b: &Board) -> String {
        write_board(b).unwrap()
    }

    fn resolved(text: &str, side: &str) -> String {
        let mut on = "both";
        text.lines().filter(|l| {
            on = if l.starts_with("<<<<<<<") {
                "ours"
            } else if l.starts_with("=======") {
                "theirs"
            } else if l.starts_with(">>>>>>>") {
                "both"
            } else {
                return on == "both" || on == side;
            };
            false
        }).map(|l| format!("{l}\n")).collect()
    }

    #[test]
    fn a_net_renamed_on_both_sides_keeps_constraints_with_the_side_chosen() {
        let mut base = board(&["GND", "VCC"], &[(10, "GND"), (11, "VCC")]);
        base.classes = vec![NetClass { name: "Power".into(), nets: vec!["VCC".into()] }];
        base.pairs = vec![DiffPair { name: "Supply".into(), positive: "VCC".into(), negative: "GND".into() }];
        let mut rule = Rule::new(RuleKind::Width, "Power", 1);
        rule.set_scope1("InNet('VCC')");
        base.rules.push(rule);
        let renaming = |name: &str| {
            let mut b = base.clone();
            b.nets.iter_mut().for_each(|n| if n.name == "VCC" { n.name = name.into() });
            let mut to = BTreeMap::new();
            to.insert("VCC".to_string(), name.to_string());
            b.rename_constraints(&to);
            b
        };
        let (ours, theirs) = (renaming("+3V3"), renaming("VDD"));
        let m = merge(&text(&base), &text(&ours), &text(&theirs));
        assert!(m.conflicts.iter().any(|c| c.starts_with("net VCC was renamed")), "{:?}", m.conflicts);
        for (side, name) in [("ours", "+3V3"), ("theirs", "VDD")] {
            let b = read_board(&resolved(&m.text, side)).unwrap();
            assert_eq!(b.classes[0].nets, [name]);
            assert_eq!((b.pairs[0].positive.as_str(), b.pairs[0].negative.as_str()), (name, "GND"));
            assert_eq!(b.rules[0].scope1(), format!("InNet('{name}')"));
            let p = merge_prefer(&text(&base), &text(&ours), &text(&theirs), Some(side));
            assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
            let b = read_board(&p.text).unwrap();
            assert_eq!(b.classes[0].nets, [name]);
            assert_eq!(b.rules[0].scope1(), format!("InNet('{name}')"));
        }
    }
}
