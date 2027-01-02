//! Nets are written back by name. The model's net `k` becomes Nets6 record `k`, so after a delete,
//! rename or reorder every reference in the file is renumbered or renamed to match, before the
//! edited items are compared. What cannot be followed refuses the export.

use super::{Report, by_origin};
use crate::Error;
use coppercraft_altium::pcb::{Data, PcbDoc, PropRec, PropRecord, Primitive, Record, Records};
use coppercraft_model::pcb::{Board, Item, Kind};
use std::collections::{BTreeMap, BTreeSet};

/// Property streams with nothing that refers to a net, or (Board6, Classes6, ...) handled below.
const KNOWN: [&str; 24] = ["PrimitiveParameters", "Nets6", "Classes6", "DifferentialPairs6", "Polygons6", "Board6", "Components6", "SignalClasses", "Advanced Placer Options6", "Design Rule Checker Options6", "Pin Swap Options6", "ExtendedPrimitiveInformation", "UniqueIDPrimitiveInformation", "FileVersionInfo", "PadViaLibrary", "PadViaLibraryCache", "PadViaLibraryLinks", "TRoutingViaStyleViolation", "UnionNames", "SmartUnions", "Textures", "Embeddeds6", "Coordinates6", "ModelsNoEmbed"];

/// Lists of names, layer kinds and pad templates, whose records are not all read: none is about a net.
const NO_NETS: [&str; 3] = ["Coordinates6", "LayerKindMapping", "PadViaLibraryCache"];

/// The ConstraintManager data of a board without constraints: nothing, compressed, as base64.
const NO_CONSTRAINTS: &str = "eNoDAAAAAAE=";

pub(super) struct Plan {
    /// For each net of the board, the file's record it keeps (with its properties and unique id).
    record: Vec<Option<usize>>,
    /// For each net of the file, where its copper is now. None: it is on no net.
    copper: Vec<Option<usize>>,
    /// Lower case old name to the new one, None for a net that is gone.
    names: BTreeMap<String, Option<String>>,
}

impl Plan {
    /// Every net of the file keeps its number: at most some are appended.
    fn in_place(&self) -> bool {
        self.copper.iter().enumerate().all(|(k, j)| *j == Some(k))
    }

    /// What became of the file's nets, by name: "net VCC was renamed 3V3 here".
    fn said(&self, doc: &PcbDoc) -> String {
        const MOST: usize = 12;
        let was: Vec<String> = doc.nets().iter().map(|r| r.get("NAME").unwrap_or_default()).collect();
        let mut said: Vec<String> = was.iter().filter_map(|n| Some(self.names.get(&n.to_lowercase())?.as_ref().map_or_else(|| format!("net {n} was deleted"), |to| format!("net {n} was renamed {to}")))).collect();
        if said.is_empty() {
            said = was.iter().zip(&self.copper).enumerate().filter(|(k, (_, j))| **j != Some(*k)).map(|(_, (n, _))| format!("net {n} has another place in the list of nets")).collect();
        }
        let more = said.len().saturating_sub(MOST);
        said.truncate(MOST);
        if more > 0 {
            said.push(format!("{more} more were changed"));
        }
        format!("{} here", said.join(", "))
    }

    /// A rule scope of the file as [`apply`] leaves it.
    pub(super) fn scope(&self, expr: &str) -> String {
        rename_in_scope(expr, &self.names).0
    }
}

/// The net of every item that came from the file, keyed by where it came from.
fn item_nets(b: &Board, file: &str) -> BTreeMap<(String, u32, String), Option<u32>> {
    let net = |it: &Item| it.net.map(|n| n.0);
    let mut out: BTreeMap<_, _> = by_origin(b, file).into_iter().map(|((s, i), (it, _))| ((s, i, String::new()), net(it))).collect();
    // Internal planes are pours made from the board record, one a layer.
    for it in &b.items {
        if let (Some(o), Kind::Pour(p)) = (&it.origin, &it.kind)
            && o.file == file
            && o.stream == "Board6"
        {
            out.insert((o.stream.clone(), o.index, format!("{:?}", p.layer)), net(it));
        }
    }
    out
}

/// Match the file's nets to the board's, by name, and where a name is gone by what its copper is
/// on now. `reference` is the board as the file imports.
pub(super) fn plan(board: &Board, reference: &Board, file: &str) -> Plan {
    let (old, new) = (&reference.nets, &board.nets);
    let mut copper: Vec<Option<usize>> = vec![None; old.len()];
    let mut record: Vec<Option<usize>> = vec![None; new.len()];
    let (was, now) = (item_nets(reference, file), item_nets(board, file));
    let mut targets: Vec<BTreeSet<Option<u32>>> = vec![BTreeSet::new(); old.len()];
    let mut sources: Vec<BTreeSet<Option<u32>>> = vec![BTreeSet::new(); new.len()];
    for (key, to) in &now {
        let Some(from) = was.get(key) else { continue };
        if let Some(t) = from.and_then(|k| targets.get_mut(k as usize)) {
            t.insert(*to);
        }
        if let Some(s) = to.and_then(|j| sources.get_mut(j as usize)) {
            s.insert(*from);
        }
    }
    // The copper says first: all of one net's items on one net that holds no others, under a
    // name the file does not have (a rename), or under one whose items left it (a swap).
    let on_old = |name: &str| old.iter().position(|n| n.name == name);
    let on_new = |name: &str| new.iter().position(|n| n.name == name);
    let left = |m: usize, j: usize| !targets[m].is_empty() && !targets[m].contains(&Some(j as u32));
    let taken = |i: usize, k: usize| !sources[i].is_empty() && !sources[i].contains(&Some(k as u32));
    for k in 0..old.len() {
        let Some(j) = targets[k].first().copied().flatten().filter(|_| targets[k].len() == 1).map(|j| j as usize) else { continue };
        if j >= new.len() || sources[j].len() != 1 || !sources[j].contains(&Some(k as u32)) || old[k].name == new[j].name {
            continue;
        }
        let renamed = on_new(&old[k].name).is_none() && on_old(&new[j].name).is_none();
        let swapped = on_old(&new[j].name).is_some_and(|m| left(m, j)) && on_new(&old[k].name).is_some_and(|i| taken(i, k));
        if renamed || swapped {
            (copper[k], record[j]) = (Some(j), Some(k));
        }
    }
    // The rest by name.
    for (k, net) in old.iter().enumerate() {
        if copper[k].is_some() {
            continue;
        }
        let free = |j: &usize| record[*j].is_none() && new[*j].name == net.name;
        // Its own number first, so an untouched table stays as it is when names repeat.
        if let Some(j) = Some(k).filter(|j| *j < new.len() && free(j)).or_else(|| (0..new.len()).find(free)) {
            (copper[k], record[j]) = (Some(j), Some(k));
        }
    }
    let gone: Vec<usize> = (0..old.len()).filter(|&k| copper[k].is_none()).collect();
    let fresh: Vec<usize> = (0..new.len()).filter(|&j| record[j].is_none()).collect();
    let mut names: BTreeMap<String, Option<String>> = old.iter().enumerate().map(|(k, n)| (n.name.to_lowercase(), copper[k].map(|j| new[j].name.clone()))).collect();
    // A net with no items has nothing to tell by: one gone and one new in its place keeps the
    // record and its names. No copper follows this guess.
    if let ([k], [j]) = (gone.as_slice(), fresh.as_slice())
        && k == j
        && targets[*k].is_empty()
        && sources[*j].is_empty()
    {
        record[*j] = Some(*k);
        names.insert(old[*k].name.to_lowercase(), Some(new[*j].name.clone()));
    }
    names.retain(|k, v| v.as_ref().is_none_or(|v| !old.iter().any(|n| n.name.to_lowercase() == *k && n.name == *v)));
    Plan { record, copper, names }
}

fn framed<T: Primitive>(r: &Records<T>) -> bool {
    r.tail.is_empty() && r.items.iter().all(|i| i.main().len() >= 5)
}

fn no_constraints(r: &Records<PropRecord>) -> bool {
    r.tail.is_empty() && r.items.iter().all(|c| c.raw()[4..].iter().copied().eq(NO_CONSTRAINTS.encode_utf16().chain([0]).flat_map(u16::to_le_bytes)))
}

/// The xSignal classes that name a changed net.
fn x_signals(plan: &Plan, r: &Records<PropRecord>) -> Vec<String> {
    r.items.iter().filter(|p| members(p).iter().any(|(_, m)| plan.names.contains_key(&m.to_lowercase()))).map(|p| p.get("NAME").unwrap_or_default()).collect()
}

/// A rename moves no net number and is written, but what is not read keeps the old name: say so.
fn old_names(plan: &Plan, doc: &PcbDoc, file: &str, report: &mut Report) {
    let mut left = vec![];
    if let Some(Data::Props(r)) = doc.streams.get("ConstraintManager")
        && !no_constraints(r)
    {
        left.push("constraints (Constraint Manager)".to_string());
    }
    if let Some(Data::Props(r)) = doc.streams.get("SignalClasses") {
        left.extend(x_signals(plan, r).into_iter().map(|c| format!("xSignal class {c}")));
    }
    if !left.is_empty() {
        report.warnings.push(format!("{file}: {}, and these parts of the file are not rewritten and may still use the old name: {}. Check them in Altium", plan.said(doc), left.join(", ")));
    }
}

/// Refuse before anything is written if renumbering would leave a stale reference behind.
pub(super) fn check(plan: &Plan, doc: &PcbDoc, file: &str) -> Result<(), Error> {
    if plan.in_place() {
        return Ok(());
    }
    for (name, data) in &doc.streams {
        let ok = match data {
            Data::Tracks(r) => framed(r),
            Data::Arcs(r) => framed(r),
            Data::Vias(r) => framed(r),
            Data::Pads(r) => framed(r),
            Data::Fills(r) => framed(r),
            Data::Texts(r) => framed(r),
            Data::Regions(r) => framed(r),
            Data::Bodies(r) => framed(r),
            Data::Rules(r) => name == "Dimensions6" || r.tail.is_empty(),
            Data::WideStrings(_) | Data::Models(_) | Data::UnionNames(_) | Data::Opaque(_) => true,
            Data::Props(r) => match name.as_str() {
                n if NO_NETS.contains(&n) => true,
                "ConstraintManager" => no_constraints(r),
                "Connections6" => r.tail.is_empty() && r.items.iter().all(|c| c.raw().len() >= LINE_NET + 2),
                // Signal classes name xSignals; one that names a changed net is not followed.
                "SignalClasses" => r.tail.is_empty() && x_signals(plan, r).is_empty(),
                n if KNOWN.contains(&n) || n == "FromTos6" || is_marks(r) => r.tail.is_empty(),
                _ => r.is_empty() && r.tail.is_empty(),
            },
        };
        if !ok {
            let what = match data {
                Data::Props(r) if name == "SignalClasses" && r.tail.is_empty() => format!("xSignal classes {}", x_signals(plan, r).join(", ")),
                Data::Props(_) if name == "ConstraintManager" => "constraints (its ConstraintManager data)".into(),
                _ => format!("{name} data"),
            };
            return Err(Error::Read { path: file.into(), msg: format!("{}, and the file's {what} may refer to nets in a way that cannot be rewritten (nothing was written). Undo that change here and export again, then make it in Altium and load it with project.reload_altium; or to keep it here, write new Altium files without what only the original holds: run export.altium with \"new_files\": true", plan.said(doc)) });
        }
    }
    Ok(())
}

/// Where a ratsnest line has its net: after the length, the layer and the flags.
const LINE_NET: usize = 7;

/// WaivedViolations, or the stream of one kind of violation.
fn is_marks(r: &Records<PropRecord>) -> bool {
    r.items.first().is_some_and(|r| r.contains("RULEINDEX"))
}

/// What is not copper but belongs to nets: ratsnest lines, from-tos, length tuning and violations.
/// Those of a deleted net go with it; tuning stays, as its copper does.
fn follow_others(plan: &Plan, doc: &mut PcbDoc) {
    let mut gone = [("Connection", BTreeSet::new()), ("FromTo", BTreeSet::new())];
    for (name, data) in &mut doc.streams {
        let Data::Props(r) = data else { continue };
        match name.as_str() {
            "Connections6" if !plan.in_place() => {
                for (n, c) in r.items.iter_mut().enumerate() {
                    let mut raw = c.raw().to_vec();
                    let Some(&to) = plan.copper.get(usize::from(u16::from_le_bytes([raw[LINE_NET], raw[LINE_NET + 1]]))) else { continue };
                    let Some(to) = to else {
                        gone[0].1.insert(n);
                        continue;
                    };
                    raw[LINE_NET..LINE_NET + 2].copy_from_slice(&(to as u16).to_le_bytes());
                    *c = PropRecord::from_raw(raw);
                }
                super::remove_at(&mut r.items, &gone[0].1);
            }
            "FromTos6" | "SmartUnions" => {
                for (n, c) in r.items.iter_mut().enumerate() {
                    // What is tuned is the net itself, or a pair by its own name.
                    let keys = if c.get("TUNEDOBJECT") == c.get("NETNAME") { &["NET", "NETNAME", "OTHERNETNAME", "TUNEDOBJECT"][..] } else { &["NET", "NETNAME", "OTHERNETNAME"] };
                    for key in keys {
                        match c.get(key).and_then(|v| plan.names.get(&v.to_lowercase())) {
                            Some(Some(to)) => set(c, key, to),
                            Some(None) if name == "FromTos6" => _ = gone[1].1.insert(n),
                            _ => {}
                        }
                    }
                }
                if name == "FromTos6" {
                    super::remove_at(&mut r.items, &gone[1].1);
                }
            }
            _ if !plan.in_place() && is_marks(r) => r.items.retain_mut(|r| {
                [1, 2].into_iter().filter(|n| ["ID", "KIND"].iter().any(|k| r.get(&format!("PRIM{n}{k}")).is_some_and(|v| v.eq_ignore_ascii_case("Net")))).collect::<Vec<_>>().into_iter().all(|n| {
                    let key = format!("PRIM{n}INDEX");
                    let Some(&to) = r.get_i64(&key).and_then(|k| plan.copper.get(usize::try_from(k).ok()?)) else { return true };
                    if let Some(to) = to {
                        r.set(&key, &to.to_string());
                    }
                    to.is_some()
                })
            }),
            _ => {}
        }
    }
    for (object, gone) in gone.iter().filter(|g| !g.1.is_empty()) {
        super::close_up(doc, object, gone);
    }
}

fn renumber<T: Primitive>(r: &mut Records<T>, copper: &[Option<usize>]) {
    for i in &mut r.items {
        if let Some(k) = i.net() {
            let to = copper.get(k as usize).copied().flatten().map(|j| j as u16);
            if to != Some(k) {
                i.set_net(to);
            }
        }
    }
}

/// Set `key`, and its `%UTF8%` twin (the one read back) when there is one or the text is not
/// plain ASCII.
fn set<const P: usize>(r: &mut PropRec<P>, key: &str, value: &str) {
    if !super::setup::set_text(r, key, value) {
        r.set(key, value);
    }
}

/// Give a class record these members in place of its own, as `M0`, `M1`, ...
pub(super) fn set_members<'a>(r: &mut PropRecord, now: impl Iterator<Item = &'a String>) {
    for (n, _) in members(r) {
        r.remove(&format!("M{n}"));
        r.remove(&format!("%UTF8%M{n}"));
    }
    for (n, m) in now.enumerate() {
        set(r, &format!("M{n}"), m);
    }
}

/// The `M0`, `M1`, ... members of a class record, in order.
pub(super) fn members(r: &PropRecord) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = r.pairs().into_iter().filter_map(|(k, _)| k.strip_prefix('M').and_then(|n| n.parse().ok())).filter_map(|n: u32| Some((n, r.get(&format!("M{n}"))?))).collect();
    out.sort_by_key(|m| m.0);
    out
}

/// `InNet('..')` in a rule scope with the nets' new names, and the names that are gone. Names
/// match without regard to case, as in Altium; `InNetClass` is left alone.
pub(crate) fn rename_in_scope(expr: &str, names: &BTreeMap<String, Option<String>>) -> (String, Vec<String>) {
    let (mut out, mut gone, mut rest) = (String::new(), vec![], expr);
    // ASCII lowering keeps every byte position.
    while let Some(at) = rest.to_ascii_lowercase().find("innet") {
        let after = &rest[at + 5..];
        let quoted = after.trim_start().strip_prefix('(').and_then(|a| a.trim_start().strip_prefix('\''));
        let found = quoted.and_then(|q| q.find('\'').map(|end| (rest.len() - q.len(), &q[..end])));
        let Some((start, name)) = found else {
            out.push_str(&rest[..at + 5]);
            rest = after;
            continue;
        };
        out.push_str(&rest[..start]);
        match names.get(&name.to_lowercase()) {
            Some(Some(new)) => out.push_str(new),
            Some(None) => {
                gone.push(name.to_string());
                out.push_str(name);
            }
            None => out.push_str(name),
        }
        rest = &rest[start + name.len()..];
    }
    out.push_str(rest);
    (out, gone)
}

/// Make `doc`'s net table the board's and point every reference at it.
pub(super) fn apply(plan: &Plan, board: &Board, doc: &mut PcbDoc, file: &str, report: &mut Report) {
    let was = doc.nets().to_vec();
    if !plan.names.is_empty() {
        old_names(plan, doc, file, report);
    }
    let table: Vec<PropRecord> = board
        .nets
        .iter()
        .zip(&plan.record)
        .map(|(n, k)| match k.and_then(|k| was.get(k)) {
            Some(r) => {
                let mut r = r.clone();
                if r.get("NAME").unwrap_or_default() != n.name {
                    set(&mut r, "NAME", &n.name);
                    *report.changed.entry("Nets6".into()).or_default() += 1;
                }
                r
            }
            None => {
                *report.added.entry("Nets6".into()).or_default() += 1;
                PropRecord::from_pairs(&[("SELECTION", "FALSE"), ("LAYER", "TOP"), ("LOCKED", "FALSE"), ("POLYGONOUTLINE", "FALSE"), ("USERROUTED", "TRUE"), ("KEEPOUT", "FALSE"), ("UNIONINDEX", "0"), ("PRIMITIVELOCK", "FALSE"), ("NAME", n.name.as_str()), ("VISIBLE", "TRUE")])
            }
        })
        .collect();
    let deleted = (0..was.len()).filter(|k| !plan.record.contains(&Some(*k))).count();
    if deleted > 0 {
        *report.deleted.entry("Nets6".into()).or_default() += deleted;
    }
    if table != was {
        *doc.nets_mut() = table;
    }
    if plan.in_place() && plan.names.is_empty() {
        return;
    }
    follow_others(plan, doc);
    let copper = &plan.copper;
    for data in doc.streams.values_mut() {
        match data {
            Data::Tracks(r) => renumber(r, copper),
            Data::Arcs(r) => renumber(r, copper),
            Data::Vias(r) => renumber(r, copper),
            Data::Pads(r) => renumber(r, copper),
            Data::Fills(r) => renumber(r, copper),
            Data::Texts(r) => renumber(r, copper),
            Data::Regions(r) => renumber(r, copper),
            Data::Bodies(r) => renumber(r, copper),
            _ => {}
        }
    }
    if !doc.polygons().is_empty() {
        for p in doc.polygons_mut() {
            let Some(k) = p.get_i64("NET").and_then(|v| usize::try_from(v).ok()).filter(|k| *k < copper.len()) else { continue };
            match copper[k] {
                Some(j) if j != k => p.set("NET", &j.to_string()),
                Some(_) => {}
                None => {
                    p.remove("NET");
                }
            }
        }
    }
    // Names are looked up once each, so two nets can swap theirs.
    let new_name = |v: &str| plan.names.get(&v.to_lowercase());
    if !doc.board_records().is_empty() {
        for r in doc.board_records_mut() {
            for (key, value) in r.pairs() {
                if (key.ends_with("NETNAME") || key == "RESTORENET")
                    && let Some(to) = new_name(&value)
                {
                    r.set(&key, to.as_deref().unwrap_or("(No Net)"));
                }
            }
        }
    }
    if !doc.classes().is_empty() {
        for c in doc.classes_mut() {
            if c.get_i64("KIND") != Some(0) {
                continue;
            }
            let had = members(c);
            if !had.iter().any(|(_, m)| new_name(m).is_some()) {
                continue;
            }
            let kept: Vec<String> = had.iter().filter_map(|(_, m)| new_name(m).map_or_else(|| Some(m.clone()), Clone::clone)).collect();
            set_members(c, kept.iter());
        }
    }
    if !doc.rules().is_empty() {
        for r in doc.rules_mut() {
            for key in ["SCOPE1EXPRESSION", "SCOPE2EXPRESSION"] {
                let Some(expr) = r.get(key) else { continue };
                let (now, gone) = rename_in_scope(&expr, &plan.names);
                for net in gone {
                    report.warnings.push(format!("{file}: rule {} still applies to net {net}, which was deleted: change or remove it in Altium", r.get("NAME").unwrap_or_default()));
                }
                if now != expr {
                    set(r, key, &now);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_follow_renames_exactly() {
        let names = BTreeMap::from([("vcc".to_string(), Some("3V3".to_string())), ("a".into(), Some("B".into())), ("b".into(), Some("A".into())), ("old".into(), None)]);
        let (out, gone) = rename_in_scope("InNet('VCC') or innet ( 'a' ) or InNet('b') or InNetClass('vcc') or InNet('VCC2') or InNet('Old')", &names);
        assert_eq!(out, "InNet('3V3') or innet ( 'B' ) or InNet('A') or InNetClass('vcc') or InNet('VCC2') or InNet('Old')");
        assert_eq!(gone, ["Old"]);
    }
}
