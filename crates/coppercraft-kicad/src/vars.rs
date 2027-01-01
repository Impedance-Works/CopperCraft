//! KiCad variant nodes for the parts of a board and its sheets.

use crate::sexpr::{Edits, Node, Ref, node};
use crate::project::VARIANT;
use coppercraft_model::{Project, Variant};

/// The project's named variants, by designator for the board `bi`, or for the sheets with none.
pub fn named(project: &Project, board: Option<usize>) -> Vec<(String, Variant)> {
    let legacy = |r: &coppercraft_model::PartRef| matches!(r, coppercraft_model::PartRef::Legacy(_));
    let has_legacy = project.variants.iter().any(|v| v.not_fitted.iter().chain(&v.not_in_bom).chain(&v.not_in_pos_files).chain(&v.not_on_board).chain(v.overrides.iter().map(|(r, _)| r)).any(legacy));
    let mut copy = None;
    if has_legacy {
        let mut c = project.clone();
        coppercraft_connect::variants::load(&mut c);
        copy = Some(c);
    }
    let project = copy.as_ref().unwrap_or(project);
    let b = board.and_then(|i| project.boards.get(i).map(|b| &**b));
    project.variants.iter().filter(|v| v.name != VARIANT).filter_map(|v| coppercraft_connect::variants::view(project, Some(&v.name), b).map(|view| (v.name.clone(), view))).collect()
}

fn yes_no(on: bool) -> &'static str {
    if on { "yes" } else { "no" }
}

/// The fields a variant changes on `designator`.
fn fields(v: &Variant, designator: &str) -> Vec<Node> {
    v.overrides.iter().filter(|(d, q)| {
        d == designator && !q.name.trim().is_empty() && !q.name.starts_with('_') && !["LibReference", "Verified", "Footprint", "Reference"].iter().any(|n| q.name.eq_ignore_ascii_case(n))
    }).map(|(_, q)| node("field").child(node("name").str(&q.name)).child(node("value").str(&q.value))).collect()
}

/// The variant nodes of symbol `designator`: it is left off, out of the BOM or the position files,
/// or off the board, as `off` makes `dnp` differ and the three flags are set.
pub fn symbol(variants: &[(String, Variant)], designator: &str, off: bool) -> Vec<Node> {
    let mut out = vec![];
    for (name, v) in variants {
        let has = |list: &[String]| list.iter().any(|d| d == designator);
        let mut kids = vec![];
        if has(&v.not_fitted) != off {
            kids.push(node("dnp").atom(yes_no(has(&v.not_fitted))));
        }
        if has(&v.not_in_bom) {
            kids.push(node("in_bom").atom("no"));
        }
        if has(&v.not_in_pos_files) {
            kids.push(node("in_pos_files").atom("no"));
        }
        if has(&v.not_on_board) {
            kids.push(node("on_board").atom("no"));
        }
        kids.extend(fields(v, designator));
        if !kids.is_empty() {
            out.push(node("variant").child(node("name").str(name)).children(kids));
        }
    }
    out
}

/// The variant nodes of footprint `designator`: it is left off or excluded from the BOM or the
/// position files.
pub fn board(variants: &[(String, Variant)], designator: &str, off: bool) -> Vec<Node> {
    let mut out = vec![];
    for (name, v) in variants {
        let has = |list: &[String]| list.iter().any(|d| d == designator);
        let mut kids = vec![];
        if has(&v.not_fitted) != off {
            kids.push(node("dnp").atom(yes_no(has(&v.not_fitted))));
        }
        if has(&v.not_in_bom) {
            kids.push(node("exclude_from_bom").atom("yes"));
        }
        if has(&v.not_in_pos_files) {
            kids.push(node("exclude_from_pos_files").atom("yes"));
        }
        kids.extend(fields(v, designator));
        if !kids.is_empty() {
            out.push(node("variant").child(node("name").str(name)).children(kids));
        }
    }
    out
}

fn flag_group(n: &Node) -> Option<u8> {
    match n.head()? {
        "dnp" => Some(0),
        "in_bom" | "exclude_from_bom" => Some(1),
        "in_pos_files" | "exclude_from_pos_files" => Some(2),
        "on_board" => Some(3),
        _ => None,
    }
}

/// What a variant child sets: a flag, or the field of one name.
fn key(n: &Node) -> Option<(u8, &str)> {
    match flag_group(n) {
        Some(g) => Some((g, "")),
        None if n.head() == Some("field") => Some((4, n.find("name")?.arg(0)?)),
        None => None,
    }
}

fn variant_name(n: &Node) -> Option<&str> {
    n.find("name").and_then(|x| x.arg(0))
}

fn named_node<'n>(list: &'n [Node], name: &str) -> Option<&'n Node> {
    list.iter().find(|v| variant_name(v).unwrap_or("") == name)
}

/// The variant node `old` with what differs between `was` and `now`, the nodes the design as read
/// and as it is would get. Everything else stays as `old` has it.
fn merge_one(old: &Node, was: Option<&Node>, now: Option<&Node>) -> Option<Node> {
    let Node::List(items) = old else { return now.cloned() };
    let of = |v: Option<&Node>, k: (u8, &str)| match v {
        Some(Node::List(c)) => c.iter().find(|c| key(c) == Some(k)).cloned(),
        _ => None,
    };
    let mut out = vec![];
    for c in items {
        match key(c).filter(|&k| of(was, k) != of(now, k)) {
            Some(k) => out.extend(of(now, k)),
            None => out.push(c.clone()),
        }
    }
    if let Some(Node::List(new)) = now {
        out.extend(new.iter().filter(|c| key(c).is_some_and(|k| of(was, k).as_ref() != Some(*c) && !items.iter().any(|o| key(o) == Some(k)))).cloned());
    }
    // The word `variant` and its name alone say nothing.
    (out.len() > 2).then_some(Node::List(out))
}

/// `old` variant nodes with the changes from `was` to `now`, see [`merge_one`]. One of a variant the
/// project no longer has is dropped.
pub fn merge(old: &[Node], was: &[Node], now: &[Node], project: &[String]) -> Vec<Node> {
    let mut out = vec![];
    for o in old {
        let name = variant_name(o).unwrap_or("");
        if !(name.is_empty() || name == VARIANT || project.iter().any(|p| p == name)) {
            continue;
        }
        let (w, x) = (named_node(was, name), named_node(now, name));
        if w == x {
            out.push(o.clone());
        } else {
            out.extend(merge_one(o, w, x));
        }
    }
    for x in now {
        let name = variant_name(x).unwrap_or("");
        let w = named_node(was, name);
        if named_node(old, name).is_none() && w != Some(x) {
            out.extend(merge_one(&node("variant").child(node("name").str(name)), w, Some(x)));
        }
    }
    out
}

/// Change footprint `n`'s variant nodes from what `was` says of it to what `now` does. Each side
/// is the variants, the designator and whether it is not populated. Whether anything was changed.
pub fn edit_footprint<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: Side, now: Side) -> bool {
    let old: Vec<Node> = n.find_all("variant").map(|v| v.to_node()).collect();
    let project: Vec<String> = now.0.iter().map(|(n, _)| n.clone()).collect();
    let merged = merge(&old, &board(was.0, was.1, was.2), &board(now.0, now.1, now.2), &project);
    for (o, r) in old.iter().zip(n.find_all("variant")) {
        match named_node(&merged, variant_name(o).unwrap_or("")) {
            Some(m) if m == o => {}
            Some(m) => e.replace(r, m),
            None => e.remove(r),
        }
    }
    for m in &merged {
        if named_node(&old, variant_name(m).unwrap_or("")).is_none() {
            e.append(n, m);
        }
    }
    old != merged
}

/// The variants, a designator and whether it is not populated.
pub type Side<'v> = (&'v [(String, Variant)], &'v str, bool);
