//! What Suggest Tuning looks at: one length group, or one pair for skew. The one holding what is
//! selected or under the pointer comes first, else the nearest over its limit to the view.

use super::tune_suggest_report::ReportMode;
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Board, Kind, NetId};
use coppercraft_route::group_limits;
use std::collections::HashMap;

/// One thing `pcb.tuning.suggest` can be asked about.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Target {
    /// The rule in inter mode, the pair in intra mode.
    pub name: String,
    pub nets: Vec<NetId>,
    over: bool,
}

/// Every target of the board, those over their limit first and then by how near `centre` they are.
/// Measures every net in them, so not for the window's thread.
pub(super) fn targets(b: &Board, mode: ReportMode, centre: Point) -> Vec<Target> {
    let limits = group_limits(b);
    let mut out: Vec<Target> = Vec::new();
    match mode {
        ReportMode::Inter => {
            for g in &limits.inter {
                let over = g.nets.iter().any(|n| matches!((&n.target, n.tolerance), (Ok(t), Some(tol)) if t - n.length > tol));
                let nets = g.nets.iter().map(|n| n.net);
                match out.iter_mut().find(|t| t.name == g.rule) {
                    Some(t) => {
                        t.nets.extend(nets);
                        t.over |= over;
                    }
                    None => out.push(Target { name: g.rule.clone(), nets: nets.collect(), over }),
                }
            }
        }
        ReportMode::Intra => out.extend(limits.pairs.iter().map(|p| Target { name: p.pair.name.clone(), nets: vec![p.pair.pos, p.pair.neg], over: p.intra_net.is_some() })),
    }
    let mut near: HashMap<NetId, i128> = HashMap::new();
    for item in &b.items {
        if let (Some(net), Kind::Track { a, b, .. }) = (item.net, &item.kind) {
            let (dx, dy) = ((a.x + b.x) / 2 - centre.x, (a.y + b.y) / 2 - centre.y);
            let d = i128::from(dx).pow(2) + i128::from(dy).pow(2);
            near.entry(net).and_modify(|old| *old = d.min(*old)).or_insert(d);
        }
    }
    out.sort_by_cached_key(|t| (!t.over, t.nets.iter().filter_map(|n| near.get(n)).min().copied().unwrap_or(i128::MAX)));
    out
}

/// The first target holding a net in hand.
pub(super) fn held<'a>(targets: &'a [Target], hand: &[NetId]) -> Option<&'a Target> {
    hand.iter().find_map(|net| targets.iter().find(|t| t.nets.contains(net)))
}

/// The target Tab goes to after `at`: the next one over its limit.
pub(super) fn after<'a>(targets: &'a [Target], at: Option<&str>) -> Option<&'a Target> {
    let i = targets.iter().position(|t| Some(t.name.as_str()) == at)?;
    targets[i + 1..].iter().chain(&targets[..i]).find(|t| t.over)
}
