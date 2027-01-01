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

/// Whether a field is one [`fields`] writes, so an old one of the variant is replaced or dropped.
fn managed_field(name: &str) -> bool {
    !name.trim().is_empty() && !name.starts_with('_') && !["LibReference", "Verified", "Footprint", "Reference"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// Which flag a variant child is: dnp, in the BOM, in the position files, or on the board.
fn flag_group(n: &Node) -> Option<u8> {
    match n.head()? {
        "dnp" => Some(0),
        "in_bom" | "exclude_from_bom" => Some(1),
        "in_pos_files" | "exclude_from_pos_files" => Some(2),
        "on_board" => Some(3),
        _ => None,
    }
}

fn variant_name(n: &Node) -> Option<&str> {
    n.find("name").and_then(|x| x.arg(0))
}

/// The variant node `old` with what `want` says, keeping what the model cannot hold.
fn merge_one(old: &Node, want: Option<&Node>, managed: &[u8]) -> Option<Node> {
    let Node::List(old_items) = old else { return want.cloned() };
    let head = old_items.first()?.clone();
    let name_node = old_items.iter().skip(1).find(|c| c.head() == Some("name")).cloned()?;
    let want_items: Vec<&Node> = match want {
        Some(Node::List(v)) => v.iter().skip(1).filter(|c| c.head() != Some("name")).collect(),
        _ => vec![],
    };
    let mut used = vec![false; want_items.len()];
    let take = |pred: &dyn Fn(&Node) -> bool, used: &mut Vec<bool>| -> Option<Node> {
        for (i, w) in want_items.iter().copied().enumerate() {
            if !used[i] && pred(w) {
                used[i] = true;
                return Some(w.clone());
            }
        }
        None
    };
    let mut body = vec![];
    for c in old_items.iter().skip(1).filter(|c| c.head() != Some("name")) {
        if c.head() == Some("field") {
            let field = c.find("name").and_then(|x| x.arg(0));
            match field {
                Some(n) if managed_field(n) => {
                    if let Some(w) = take(&|w: &Node| w.head() == Some("field") && w.find("name").and_then(|x| x.arg(0)) == Some(n), &mut used) {
                        body.push(w);
                    }
                }
                _ => body.push(c.clone()),
            }
        } else if let Some(g) = flag_group(c).filter(|g| managed.contains(g)) {
            if let Some(w) = take(&|w: &Node| flag_group(w) == Some(g), &mut used) {
                body.push(w);
            } else if matches!(c.head(), Some("in_bom" | "in_pos_files" | "on_board")) && c.arg(0) == Some("yes") {
                body.push(c.clone());
            }
        } else {
            body.push(c.clone());
        }
    }
    for (i, w) in want_items.iter().enumerate() {
        if !used[i] {
            body.push((*w).clone());
        }
    }
    if body.is_empty() {
        return None;
    }
    let mut out = vec![head, name_node];
    out.extend(body);
    Some(Node::List(out))
}

/// `want` variant nodes, with old children that the model does not write kept from `old`.
pub fn merge(old: &[Node], want: &[Node], project: &[String], managed: &[u8]) -> Vec<Node> {
    let mut out = vec![];
    let mut used = vec![false; want.len()];
    for o in old {
        let name = variant_name(o).unwrap_or("");
        if let Some(i) = want.iter().position(|w| variant_name(w) == Some(name)) {
            if !used[i] {
                used[i] = true;
                if let Some(n) = merge_one(o, Some(&want[i]), managed) {
                    out.push(n);
                }
                continue;
            }
        }
        if project.iter().any(|p| p.as_str() == name) {
            if let Some(n) = merge_one(o, None, managed) {
                out.push(n);
            }
        } else if name.is_empty() || name == VARIANT {
            out.push(o.clone());
        }
    }
    for (i, w) in want.iter().enumerate() {
        if !used[i] {
            out.push(w.clone());
        }
    }
    out
}

/// Put `designator`'s variant nodes on footprint `n`, replacing any that differ.
pub fn edit_footprint<'a>(e: &mut Edits<'a>, n: Ref<'a>, variants: &[(String, Variant)], designator: &str, off: bool) {
    let want = board(variants, designator, off);
    let old: Vec<Node> = n.find_all("variant").map(|v| v.to_node()).collect();
    let project: Vec<String> = variants.iter().map(|(n, _)| n.clone()).collect();
    let merged = merge(&old, &want, &project, &[0, 1, 2]);
    if old == merged {
        return;
    }
    for o in n.find_all("variant") {
        e.remove(o);
    }
    for w in merged {
        e.append(n, &w);
    }
}
