//! A board's differential pairs: the ones it defines and the nets named like one.

use crate::pcb::{Board, NetId};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// A differential pair by its two nets.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pair {
    pub name: String,
    pub pos: NetId,
    pub neg: NetId,
}

const SUFFIXES: [(&str, &str); 3] = [("+", "-"), ("_P", "_N"), ("P", "N")];

/// The pairs defined in the Differential Pairs Editor (`board.pairs`).
pub fn defined_pairs(board: &Board) -> Vec<Pair> {
    board.pairs.iter().filter_map(|d| Some(Pair { name: d.name.clone(), pos: board.net(&d.positive)?, neg: board.net(&d.negative)? })).collect()
}

/// The pairs rule scopes mean (`InAnyDifferentialPair`): the defined ones, as in Altium, or on a
/// board that defines none the nets named like one. A supply sensed at `VIN+` and `VIN-` is no pair.
pub fn scoped_pairs(board: &Board) -> Vec<Pair> {
    if board.pairs.is_empty() { diff_pairs(board) } else { defined_pairs(board) }
}

/// The [`defined_pairs`], then every other pair of
/// nets named like a differential pair: `D+`/`D-`, `USB_P`/`USB_N`, `DP`/`DN`.
pub fn diff_pairs(board: &Board) -> Vec<Pair> {
    let mut out = defined_pairs(board);
    let mut by_name = HashMap::new();
    for (i, n) in board.nets.iter().enumerate() {
        by_name.entry(n.name.as_str()).or_insert(NetId(i as u32));
    }
    let mut taken: HashSet<NetId> = out.iter().flat_map(|q| [q.pos, q.neg]).collect();
    for (i, n) in board.nets.iter().enumerate() {
        if taken.contains(&NetId(i as u32)) {
            continue;
        }
        for (p, m) in SUFFIXES {
            let Some(stem) = n.name.strip_suffix(p).filter(|s| !s.is_empty()) else { continue };
            if let Some(&neg) = by_name.get(format!("{stem}{m}").as_str()) && !taken.contains(&neg) {
                let name = stem.trim_end_matches('_');
                out.push(Pair { name: if name.is_empty() { stem } else { name }.to_string(), pos: NetId(i as u32), neg });
                taken.extend([NetId(i as u32), neg]);
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcb::{DiffPair, Net};

    #[test]
    fn a_net_already_in_a_pair_is_not_taken_as_the_other_side() {
        let board = Board {
            nets: vec![Net { name: "VCC".into() }, Net { name: "D+".into() }, Net { name: "D-".into() }],
            pairs: vec![DiffPair { name: "Power".into(), positive: "VCC".into(), negative: "D-".into() }],
            ..Default::default()
        };
        let pairs = diff_pairs(&board);
        assert_eq!(pairs.len(), 1, "{pairs:?}");
        assert_eq!((pairs[0].name.as_str(), pairs[0].pos, pairs[0].neg), ("Power", NetId(0), NetId(2)));
    }
}
