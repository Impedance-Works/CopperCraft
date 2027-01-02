//! Copper drawn on the board that is on no net, so nothing says what it should join: most often
//! what an edit left behind. A warning under the UnRoutedNet rule, one for each connected piece.

use super::*;

impl Ctx<'_> {
    /// Text, dimensions, pours and pads (mounting holes, fiducials) have no net on purpose, and so has
    /// what a part's footprint draws (net ties, antennas, logos). A board with no nets has nothing to join.
    pub(crate) fn no_net(&mut self, board: &Board) {
        use ObjectKind::{Arc, Fill, Region, Track, Via};
        if board.nets.is_empty() {
            return;
        }
        let loose = |o: &Obj| o.net.is_none() && matches!(o.key, ItemRef::Item(_)) && matches!(self.infos[o.info].kind, Track | Arc | Via | Fill | Region);
        let idx: Vec<usize> = (0..self.objs.len()).filter(|&i| loose(&self.objs[i])).collect();
        let mut uf = self.copper_islands();
        connected::join_touching(&mut uf, idx.iter().map(|&at| connected::Piece { at, layer: self.objs[at].layer, group: (), geo: &self.objs[at].geo }).collect());
        // In the order they were drawn, each object once.
        let (mut pieces, mut place): (Vec<Vec<usize>>, HashMap<usize, usize>) = (vec![], HashMap::new());
        for i in idx {
            let at = *place.entry(uf.find(i)).or_insert(pieces.len());
            if at == pieces.len() {
                pieces.push(vec![]);
            }
            if pieces[at].last().is_none_or(|&l| self.objs[l].owner != self.objs[i].owner) {
                pieces[at].push(i);
            }
        }
        for piece in pieces {
            let first = &self.objs[piece[0]];
            let Some(rule) = applicable(self.rules, &RuleKind::UnRoutedNet, &self.infos[first.info], None) else { continue };
            let what = match piece.len() - 1 {
                0 => format!("{} is copper on no net", first.key),
                1 => format!("{} and 1 more object touching it are copper on no net", first.key),
                n => format!("{} and {n} more objects joined to it are copper on no net", first.key),
            };
            let message = format!("{}: {what}; put it on the net it belongs to, or delete it", label(rule, ""));
            let items = piece.iter().map(|&i| self.objs[i].key.clone()).collect();
            self.out.push(Violation { kind: Kind::NoNet, message, at: first.geo.bbox.centre(), items });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, net: Option<NetId>, kind: pcb::Kind) -> Item {
        Item { id: Id(id), origin: None, net, kind }
    }

    fn track(id: u64, net: Option<NetId>, layer: u8, a: (f64, f64), b: (f64, f64)) -> Item {
        let p = |(x, y)| pt(mm(x), mm(y));
        item(id, net, pcb::Kind::Track { layer: Layer::Copper(layer), a: p(a), b: p(b), width: mm(0.2) })
    }

    fn via(id: u64, at: (f64, f64)) -> Item {
        let (from, to) = (Layer::Copper(0), Layer::Copper(1));
        item(id, None, pcb::Kind::Via(Via { at: pt(mm(at.0), mm(at.1)), diameter: mm(0.6), hole: mm(0.3), from, to, mask: Default::default() }))
    }

    fn board(items: Vec<Item>) -> Board {
        Board { nets: vec![Net { name: "A".into() }], items: items.into_iter().map(Into::into).collect(), ..Default::default() }
    }

    fn found(b: &Board) -> Vec<Violation> {
        check(b).into_iter().filter(|v| v.kind == Kind::NoNet).collect()
    }

    #[test]
    fn each_connected_piece_of_copper_on_no_net_is_one_warning() {
        // A track, a via and a track on the other side, joined; a track alone; and one on a net.
        let mut b = board(vec![
            track(1, None, 0, (0.0, 0.0), (5.0, 0.0)),
            track(2, None, 0, (0.0, 9.0), (5.0, 9.0)),
            via(3, (5.0, 0.0)),
            track(4, None, 1, (5.0, 0.0), (5.0, 5.0)),
            track(5, Some(NetId(0)), 0, (0.0, 20.0), (5.0, 20.0)),
        ]);
        let v = found(&b);
        let ids: Vec<_> = v.iter().map(|v| v.items.clone()).collect();
        assert_eq!(ids, vec![vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(3)), ItemRef::Item(Id(4))], vec![ItemRef::Item(Id(2))]]);
        assert_eq!(v[0].kind.severity(), "warning");
        assert!(v[0].message.contains("Track (0mm,0mm)-(5mm,0mm) on Top Layer and 2 more objects joined to it are copper on no net; put it on"), "{}", v[0].message);
        assert!(v[1].message.contains("Track (0mm,9mm)-(5mm,9mm) on Top Layer is copper on no net"), "{}", v[1].message);
        // The other layer's track does not touch this side's copper without the via.
        b.items.remove(2);
        assert_eq!(found(&b).len(), 3);
        // A board that has no nets at all has nothing for the copper to join.
        b.nets.clear();
        assert!(found(&b).is_empty());
    }

    #[test]
    fn copper_that_has_no_net_on_purpose_is_not_warned_about() {
        let text = Text { layer: Layer::Copper(0), at: pt(0, mm(5.0)), text: "TOP".into(), height: mm(1.0), width: None, stroke: mm(0.2), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
        let pad = Pad { name: "1".into(), at: pt(0, mm(15.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None };
        let mut b = board(vec![item(1, None, pcb::Kind::Text(text)), item(2, None, pcb::Kind::Pad(pad))]);
        let footprint = Footprint { items: vec![track(3, None, 0, (0.0, 0.0), (5.0, 0.0))], ..Default::default() };
        b.components.push(Component { id: Id(10), origin: None, designator: "ANT1".into(), placement: Default::default(), footprint, params: vec![], unique_id: String::new(), locked: false, part: String::new() }.into());
        assert!(found(&b).is_empty(), "{:?}", found(&b));
    }
}
