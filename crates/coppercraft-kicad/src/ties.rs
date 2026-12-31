//! Net ties: parts whose copper joins nets on purpose.

use crate::sexpr::{Node, Ref, node};
use coppercraft_model::pcb::{Component, Kind};
use std::collections::BTreeSet;

/// The list of a footprint that says which of its pads its copper joins.
pub(crate) const TIED: &str = "net_tie_pad_groups";

/// The groups of pads that `c` joins, for KiCad, if it is a net tie: without them its copper is a short
/// there. They are those of the KiCad footprint `old`, with `renamed` for the names of its pads, and all
/// the pads as one group where that has none.
pub(crate) fn tied(old: Option<Ref>, c: &Component, renamed: &dyn Fn(&str) -> String) -> Option<Node> {
    let pads: BTreeSet<&str> = c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(&*p.name) } else { None }).filter(|n| !n.is_empty()).collect();
    if !c.is_net_tie() || pads.is_empty() {
        return None;
    }
    let groups = old.and_then(|o| o.find(TIED)).into_iter().flat_map(|g| g.children().skip(1)).filter_map(|g| g.text());
    let mut groups: Vec<Vec<String>> = groups.map(|g| g.split(',').map(|p| renamed(p.trim())).filter(|p| pads.contains(&**p)).collect::<Vec<_>>()).filter(|g| g.len() > 1).collect();
    if groups.is_empty() {
        groups.push(pads.iter().map(|p| p.to_string()).collect());
    }
    Some(groups.iter().fold(node(TIED), |n, g| n.str(&g.join(", "))))
}

/// The same for a part that is in no KiCad file yet.
pub(crate) fn all_tied(c: &Component) -> Option<Node> {
    tied(None, c, &|p| p.into())
}
