//! Whether the copper of a net still hangs together after a change: pushing a track or a via must
//! not take it off what it joined, and a new route has to reach what it says it reaches.

use super::*;
use rats::{Joined, joined};

/// The copper of `nets` on `board`, its pours left out: they are filled again round what moves.
fn only(board: &Board, nets: &HashSet<NetId>) -> Board {
    let on = |i: &Item| match &i.kind {
        pcb::Kind::Pour(_) => false,
        pcb::Kind::Pad(p) => p.net.or(i.net).is_some_and(|n| nets.contains(&n)),
        _ => i.net.is_some_and(|n| nets.contains(&n)),
    };
    let mut few = board.bare();
    few.items = board.items.iter().filter(|i| on(i)).cloned().collect();
    few.components = board.components.iter().filter(|c| c.footprint.items.iter().any(on)).cloned().collect();
    few
}

/// Whether one piece of `net`'s copper is at all the places `at`, each on a layer.
pub fn joins(board: &Board, net: NetId, at: &[(Point, Layer)]) -> bool {
    let few = only(board, &HashSet::from([net]));
    let cx = Ctx::flatten(&few, &[]);
    let mut uf = cx.connected();
    let mut there = at.iter().map(|&(p, l)| -> HashSet<usize> {
        let (spot, l) = (Geo::capsule(p, p, 0), cx.copper.pos(l));
        let on = |o: &Obj| Some(o.layer) == l && o.net == Some(net) && geom::touches(&o.geo, &spot, TOUCH);
        (0..cx.objs.len()).filter(|i| on(&cx.objs[*i])).map(|i| uf.find(i)).collect()
    });
    let Some(first) = there.next() else { return true };
    !there.fold(first, |a, b| a.intersection(&b).copied().collect()).is_empty()
}

/// Two objects that copper of one of `nets` joins on `was` and no longer on `now`. What is gone from
/// `now` is not asked for, only what it joined. Joins through a pour do not count.
pub fn parted(was: &Board, now: &Board, nets: &HashSet<NetId>) -> Option<[ItemRef; 2]> {
    let (was, now) = (only(was, nets), only(now, nets));
    let groups = |b: &Board| -> Vec<((Option<Id>, Id), ItemRef, Joined)> {
        let free = b.items.iter().map(|i| ((None, i.id), ItemRef::Item(i.id)));
        let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| ((Some(c.id), i.id), match &i.kind {
            pcb::Kind::Pad(p) => ItemRef::Pad { designator: c.designator.clone(), pad: p.name.clone() },
            _ => ItemRef::Part { designator: c.designator.clone(), id: i.id },
        })));
        free.chain(parts).zip(joined(b)).filter_map(|((id, key), j)| Some((id, key, j?))).collect()
    };
    let after: HashMap<_, usize> = groups(&now).into_iter().map(|(id, _, j)| (id, j.group)).collect();
    let mut first: HashMap<usize, (usize, ItemRef)> = HashMap::new();
    groups(&was).into_iter().find_map(|(id, key, j)| {
        let to = *after.get(&id)?;
        let (group, other) = first.entry(j.group).or_insert_with(|| (to, key.clone()));
        (*group != to).then(|| [other.clone(), key])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::{mm, pt};

    const TOP: Layer = Layer::Copper(0);

    fn track(id: u64, net: NetId, a: (f64, f64), b: (f64, f64)) -> Item {
        let p = |(x, y)| pt(mm(x), mm(y));
        Item { id: Id(id), origin: None, net: Some(net), kind: pcb::Kind::Track { layer: TOP, a: p(a), b: p(b), width: mm(0.2) } }
    }

    fn board() -> (Board, NetId) {
        let (mut b, net) = (Board::new(Id(9), "t"), NetId(0));
        b.nets.push(Net { name: "A".into() });
        b.items = [track(1, net, (0.0, 0.0), (5.0, 0.0)), track(2, net, (5.0, 0.0), (5.0, 5.0)), track(3, net, (5.0, 5.0), (9.0, 5.0))].map(Into::into).into();
        (b, net)
    }

    #[test]
    fn a_track_moved_off_what_it_joined_is_told() {
        let (was, net) = board();
        let nets = HashSet::from([net]);
        assert_eq!(parted(&was, &was, &nets), None);
        let mut now = was.clone();
        now.items[1] = track(2, net, (5.5, 0.0), (5.5, 5.0)).into();
        assert_eq!(parted(&was, &now, &nets), Some([ItemRef::Item(Id(1)), ItemRef::Item(Id(2))]));
        now.items.push(track(4, net, (5.0, 0.0), (5.5, 0.0)).into());
        assert_eq!(parted(&was, &now, &nets), None);
        // What only the piece that is gone joined counts too.
        now.items.retain(|i| i.id != Id(2));
        assert_eq!(parted(&was, &now, &nets), Some([ItemRef::Item(Id(1)), ItemRef::Item(Id(3))]));
    }

    #[test]
    fn places_are_joined_by_copper_of_the_net_on_their_layer() {
        let (b, net) = board();
        let at = |x, y| (pt(mm(x), mm(y)), TOP);
        assert!(joins(&b, net, &[at(0.0, 0.0), at(9.0, 5.0)]));
        assert!(!joins(&b, net, &[at(0.0, 0.0), at(9.0, 6.0)]));
        assert!(!joins(&b, net, &[at(0.0, 0.0), (pt(mm(9.0), mm(5.0)), Layer::Copper(1))]));
    }

    /// The net of a pad may stand on the pad alone.
    #[test]
    fn a_pad_with_its_own_net_is_copper_of_it() {
        let (mut b, net) = board();
        let pad = pcb::Pad { name: "1".into(), at: pt(mm(9.0), mm(5.0)), angle: 0.0, layer: TOP, shape: pcb::PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: Some(net) };
        b.items = vec![Item { id: Id(4), origin: None, net: None, kind: pcb::Kind::Pad(pad) }.into()];
        assert!(joins(&b, net, &[(pt(mm(9.0), mm(5.0)), TOP)]));
        assert!(!joins(&b, NetId(1), &[(pt(mm(9.0), mm(5.0)), TOP)]));
    }
}
