//! KiCad's board layers as ours, both ways. Copper goes by its place in the stack and every other
//! layer has one fixed place, so nothing has to be kept to find the way back.

use super::board::Cx;
use crate::sexpr::Node;
use coppercraft_model::pcb::Layer;

/// Layers with a job of their own here.
const NAMED: [(&str, Layer); 6] = [
    ("F.SilkS", Layer::TopOverlay),
    ("B.SilkS", Layer::BottomOverlay),
    ("F.Mask", Layer::TopSolder),
    ("B.Mask", Layer::BottomSolder),
    ("F.Paste", Layer::TopPaste),
    ("B.Paste", Layer::BottomPaste),
];

/// The mechanical layers of the rest. 9, 10 and 14 have jobs here that no KiCad layer has.
const MECHANICAL: [(&str, u8); 21] = [
    ("F.Fab", 13), ("B.Fab", 12), ("F.CrtYd", 15), ("B.CrtYd", 16),
    ("Dwgs.User", 17), ("Cmts.User", 18), ("Eco1.User", 19), ("Eco2.User", 20), ("Margin", 21), ("F.Adhes", 22), ("B.Adhes", 23),
    ("User.1", 1), ("User.2", 2), ("User.3", 3), ("User.4", 4), ("User.5", 5), ("User.6", 6), ("User.7", 7), ("User.8", 8),
    ("User.9", 24), ("Edge.Cuts", 14),
];

/// The mechanical layers that change places when a part changes sides.
pub(super) const PAIRS: [(u8, u8); 3] = [(15, 16), (13, 12), (22, 23)];

/// The mechanical layer of a KiCad layer that is a drawing layer here.
pub(super) fn mechanical(name: &str) -> Option<u8> {
    let user = || name.strip_prefix("User.").and_then(|n| n.parse::<u8>().ok()).filter(|n| (10..=45).contains(n)).map(|n| n + 15);
    MECHANICAL.iter().find(|(n, _)| *n == name).map(|(_, m)| *m).or_else(user)
}

/// The KiCad layer that is our mechanical layer `m`, or the one across the board when `flip`.
pub(crate) fn drawing(m: u8, flip: bool) -> Option<String> {
    let across = |m: u8| PAIRS.iter().find_map(|&(a, b)| if m == a { Some(b) } else if m == b { Some(a) } else { None }).unwrap_or(m);
    let m = if flip { across(m) } else { m };
    let user = || (25..=60).contains(&m).then(|| format!("User.{}", m - 15));
    MECHANICAL.iter().find(|(_, n)| *n == m).map(|(n, _)| (*n).to_string()).or_else(user)
}

/// The copper layers a board file declares, top to bottom, whatever their numbers.
pub(super) fn copper(root: &Node) -> Vec<String> {
    let Some(Node::List(table)) = root.find("layers") else { return vec![] };
    let place = |n: &str| match n {
        "F.Cu" => Some(0),
        "B.Cu" => Some(usize::MAX),
        n => n.strip_prefix("In")?.strip_suffix(".Cu")?.parse().ok(),
    };
    let mut names: Vec<(usize, String)> = table.iter().filter_map(|l| l.arg(0)).filter_map(|n| Some((place(n)?, n.to_string()))).collect();
    names.sort();
    names.into_iter().map(|(_, n)| n).collect()
}

/// The names in an object's `(layers ..)` or `(layer ..)`.
pub(super) fn names(n: &Node) -> Vec<&str> {
    match n.find("layers").or_else(|| n.find("layer")) {
        Some(Node::List(v)) => v.iter().skip(1).filter_map(Node::text).filter(|t| *t != "knockout").collect(),
        _ => vec![],
    }
}

/// Whether the layer list `names` takes in `layer`, which may be by `*.Cu` or `F&B.Cu`.
pub(super) fn takes_in(names: &[&str], layer: &str) -> bool {
    let (side, kind) = layer.split_once('.').unwrap_or((layer, ""));
    names.iter().any(|n| *n == layer || n.split_once('.').is_some_and(|(s, k)| k == kind && (s == "*" || s == "F&B" && matches!(side, "F" | "B"))))
}

impl Cx<'_> {
    /// Our layer for a KiCad one. `Edge.Cuts` is read as the board's shape, not as a layer.
    pub fn layer(&mut self, name: &str) -> Option<Layer> {
        if let Some(i) = self.copper.iter().position(|c| c == name) {
            return Some(Layer::Copper(i as u8));
        }
        if let Some((_, l)) = NAMED.iter().find(|(n, _)| *n == name) {
            return Some(*l);
        }
        let m = mechanical(name)?;
        self.used.insert((m, name.to_string()));
        Some(Layer::Mechanical(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_layers_share_a_place() {
        let names: Vec<String> = MECHANICAL.iter().map(|(n, _)| (*n).to_string()).chain((10..=45).map(|n| format!("User.{n}"))).collect();
        let mut places: Vec<u8> = names.iter().filter_map(|n| mechanical(n)).collect();
        assert_eq!(places.len(), names.len());
        places.sort_unstable();
        places.dedup();
        assert_eq!(places.len(), names.len());
        assert!(!places.contains(&9) && !places.contains(&10));
        assert!(names.iter().all(|n| mechanical(n).and_then(|m| drawing(m, false)).as_ref() == Some(n)));
        assert_eq!(drawing(13, true).as_deref(), Some("B.Fab"));
    }

    #[test]
    fn a_layer_list_takes_in_its_wildcards() {
        assert!(takes_in(&["*.Cu", "*.Mask"], "In3.Cu") && takes_in(&["F&B.Cu"], "B.Cu"));
        assert!(!takes_in(&["F&B.Cu"], "In1.Cu") && !takes_in(&["F.Cu"], "F.Mask"));
    }
}
