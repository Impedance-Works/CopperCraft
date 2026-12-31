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

/// Put `designator`'s variant nodes on footprint `n`, replacing any that differ.
pub fn edit_footprint<'a>(e: &mut Edits<'a>, n: Ref<'a>, variants: &[(String, Variant)], designator: &str, off: bool) {
    let want = board(variants, designator, off);
    let old: Vec<Ref> = n.find_all("variant").collect();
    if old.len() == want.len() && old.iter().zip(&want).all(|(o, w)| o.to_node() == *w) {
        return;
    }
    for o in old {
        e.remove(o);
    }
    for w in want {
        e.append(n, &w);
    }
}
