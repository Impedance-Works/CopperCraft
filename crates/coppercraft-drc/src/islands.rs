//! Pieces of a pour that touch no copper of their net: a pour that keeps its islands
//! (`remove_islands` off) can leave a piece cut off from the rest of the net.

use super::*;

impl Ctx<'_> {
    /// Each piece of a pour whose island removal is off that touches no copper of its net but its
    /// own fill, under the UnRoutedNet rule.
    pub(crate) fn pour_islands(&mut self, uf: &mut Uf) {
        if of_kind(self.rules, &RuleKind::UnRoutedNet).is_empty() {
            return;
        }
        let pours: HashMap<Id, String> = self.board.items.iter().filter_map(|item| {
            let pcb::Kind::Pour(p) = &item.kind else { return None };
            if p.remove_islands || p.net.or(item.net).is_none() {
                return None;
            }
            let name = if p.name.is_empty() { item.id.0.to_string() } else { format!("{:?}", p.name) };
            Some((item.id, name))
        }).collect();
        if pours.is_empty() {
            return;
        }
        // A pour on a net with no other copper has nothing to be cut off from yet.
        let mut active: HashSet<NetId> = HashSet::new();
        for o in &self.objs {
            if let Some(net) = o.net
                && self.infos[o.info].kind != ObjectKind::Polygon
            {
                active.insert(net);
            }
        }
        // The owners of the copper each object is joined to: a pour's own pieces alone are no net.
        let (mut first, mut mixed) = (HashMap::new(), HashSet::new());
        for (i, o) in self.objs.iter().enumerate() {
            let root = uf.find(i);
            let owner = *first.entry(root).or_insert(o.owner);
            if owner != o.owner {
                mixed.insert(root);
            }
        }
        let mut seen: HashSet<usize> = HashSet::new();
        let mut found = vec![];
        for (i, o) in self.objs.iter().enumerate() {
            let ItemRef::Item(id) = &o.key else { continue };
            let Some(name) = pours.get(id) else { continue };
            if self.infos[o.info].kind != ObjectKind::Polygon {
                continue;
            }
            if !o.net.is_some_and(|n| active.contains(&n)) {
                continue;
            }
            let root = uf.find(i);
            if mixed.contains(&root) || !seen.insert(root) {
                continue;
            }
            let Some(rule) = applicable(self.rules, &RuleKind::UnRoutedNet, &self.infos[o.info], None) else { continue };
            let at = o.geo.bbox.centre();
            let message = format!("{}: pour {name} has a piece at {:.3}, {:.3} mm that touches no copper of its own net; turn island removal on (pcb.pour.set) or connect it",
                label(rule, ""), to_mm(at.x), to_mm(at.y));
            found.push(Violation { kind: Kind::Unrouted, message, at, items: vec![o.key.clone()] });
        }
        self.out.extend(found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Polygon {
        Polygon::new(vec![pt(mm(x0), mm(y0)), pt(mm(x1), mm(y0)), pt(mm(x1), mm(y1)), pt(mm(x0), mm(y1))])
    }

    fn board(fill: Vec<Polygon>) -> Board {
        let track = pcb::Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(0.5), mm(2.0)), b: pt(mm(3.5), mm(2.0)), width: mm(0.25) } };
        let pour = Pour { name: "GND".into(), layer: Layer::Copper(0), outline: rect(0.0, 0.0, 14.0, 4.0).outline, net: Some(NetId(0)), order: 0, remove_islands: false, settings: Default::default(), fill: fill.into(), poured: 0 };
        Board { nets: vec![Net { name: "A".into() }], items: vec![track.into(), pcb::Item { id: Id(2), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pour(pour) }.into()], ..Default::default() }
    }

    #[test]
    fn a_cut_off_piece_of_a_pour_that_keeps_islands_is_reported_once() {
        let b = board(vec![rect(0.0, 0.0, 4.0, 4.0), rect(10.0, 0.0, 14.0, 4.0)]);
        let v: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::Unrouted).collect();
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].at, pt(mm(12.0), mm(2.0)));
        assert_eq!(v[0].items, vec![ItemRef::Item(Id(2))]);
        assert!(v[0].message.contains("pour \"GND\"") && v[0].message.contains("12.000, 2.000 mm") && v[0].message.contains("turn island removal on") && v[0].message.contains("connect it"), "{}", v[0].message);
        // Joined to the first piece, it is part of the net.
        let b = board(vec![rect(0.0, 0.0, 4.0, 4.0), rect(3.0, 0.0, 7.0, 4.0)]);
        assert!(check(&b).iter().all(|v| v.kind != Kind::Unrouted), "{:?}", check(&b));
    }
}
