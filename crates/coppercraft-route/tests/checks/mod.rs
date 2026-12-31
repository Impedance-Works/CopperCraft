//! What a route may not do, for the small cases here and for the replayed routes in `coppercraft-engine`.

use coppercraft_drc::{Kind, check, ratsnest};
use coppercraft_model::pcb::{Board, NetId};
use std::collections::BTreeMap;

/// Rule breaks by kind. What a half-finished route always has is left out, and what one track of a
/// pair or a length group cannot satisfy alone.
pub fn breaks(b: &Board) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for v in check(b) {
        if !matches!(v.kind, Kind::Unrouted | Kind::NetAntenna | Kind::UnconnectedPin | Kind::AcuteAngle | Kind::DiffPair | Kind::MatchedLength | Kind::NetLength) {
            *m.entry(format!("{:?}", v.kind)).or_default() += 1;
        }
    }
    m
}

/// Connections still missing, by net.
pub fn missing(b: &Board, but: Option<NetId>) -> BTreeMap<NetId, usize> {
    let mut m = BTreeMap::new();
    for r in ratsnest(b).iter().filter(|r| Some(r.net) != but) {
        *m.entry(r.net).or_default() += 1;
    }
    m
}
