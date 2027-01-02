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
        let pours: HashMap<Id, (String, &str)> = self.board.items.iter().filter_map(|item| {
            let pcb::Kind::Pour(p) = &item.kind else { return None };
            if p.remove_islands || p.net.or(item.net).is_none() {
                return None;
            }
            let name = if p.name.is_empty() { item.id.0.to_string() } else { format!("{:?}{}", p.name, coppercraft_pour::same_name_extra(self.board, item, p)) };
            // A repour never removes copper from a plane, so island removal is no help there.
            let plane = matches!(p.layer, Layer::Plane(_)) || coppercraft_model::copper::plane(self.board, p.layer).is_some();
            let help = if plane { "join it to the net with a via or pad of that net, or move what cuts it off" } else { "turn island removal on (pcb.pour.set) or connect it" };
            Some((item.id, (name, help)))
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
            let Some((name, help)) = pours.get(id) else { continue };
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
            let message = format!("{}: pour {name} has a piece at {:.3}, {:.3} mm that touches no copper of its own net; {help}",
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

    fn track(id: u64, net: Option<NetId>, a: (f64, f64), b: (f64, f64)) -> pcb::Item {
        pcb::Item { id: Id(id), origin: None, net, kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), width: mm(0.25) } }
    }

    fn pour(id: u64, name: &str, net: Option<NetId>, remove_islands: bool, fill: Vec<Polygon>) -> pcb::Item {
        let pour = Pour { name: name.into(), layer: Layer::Copper(0), outline: rect(-1.0, -1.0, 40.0, 6.0).outline, net, order: 0, remove_islands, settings: Default::default(), fill: fill.into(), poured: 0 };
        pcb::Item { id: Id(id), origin: None, net, kind: pcb::Kind::Pour(pour) }
    }

    fn with_items(items: Vec<pcb::Item>) -> Board {
        Board { nets: vec![Net { name: "A".into() }, Net { name: "B".into() }], items: items.into_iter().map(Into::into).collect(), ..Default::default() }
    }

    fn unrouted(b: &Board) -> Vec<Violation> {
        check(b).into_iter().filter(|v| v.kind == Kind::Unrouted).collect()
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

    #[test]
    fn same_named_pours_are_told_apart_by_layer_and_net() {
        let b = with_items(vec![
            track(1, Some(NetId(0)), (0.5, 2.0), (3.5, 2.0)),
            pour(2, "GND", Some(NetId(0)), false, vec![rect(0.0, 0.0, 4.0, 4.0), rect(10.0, 0.0, 14.0, 4.0)]),
            pcb::Item {
                id: Id(3), origin: None, net: Some(NetId(1)),
                kind: pcb::Kind::Pour(Pour { name: "GND".into(), layer: Layer::Copper(1), outline: rect(-1.0, -1.0, 40.0, 6.0).outline, net: Some(NetId(1)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 }),
            },
        ]);
        let v = unrouted(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("pour \"GND\" (Top Layer, A) has a piece"), "{}", v[0].message);
        // A unique name keeps its old wording, without layer and net.
        let b = with_items(vec![
            track(1, Some(NetId(0)), (0.5, 2.0), (3.5, 2.0)),
            pour(2, "GND", Some(NetId(0)), false, vec![rect(0.0, 0.0, 4.0, 4.0), rect(10.0, 0.0, 14.0, 4.0)]),
        ]);
        let v = unrouted(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("pour \"GND\" has a piece") && !v[0].message.contains("(Top Layer"), "{}", v[0].message);
    }

    #[test]
    fn empty_pours_and_boards_without_an_unrouted_rule_find_no_islands() {
        assert!(unrouted(&Board::default()).is_empty());
        let b = with_items(vec![track(1, Some(NetId(0)), (0.5, 2.0), (3.5, 2.0)), pour(2, "GND", Some(NetId(0)), false, vec![])]);
        assert!(unrouted(&b).is_empty(), "a pour with no fill has no pieces: {:?}", unrouted(&b));
        let b = with_items(vec![
            track(1, Some(NetId(0)), (0.5, 2.0), (3.5, 2.0)),
            pour(2, "GND", Some(NetId(0)), false, vec![rect(0.0, 0.0, 4.0, 4.0), rect(10.0, 0.0, 14.0, 4.0)]),
        ]);
        let rules = vec![Rule::new(RuleKind::Clearance, "Clearance", 1)];
        assert!(check_rules(&b, &rules).iter().all(|v| v.kind != Kind::Unrouted), "no UnRoutedNet rule, no check");
        let mut off = Rule::new(RuleKind::UnRoutedNet, "UnRoutedNet", 1);
        off.set_enabled(false);
        let rules = vec![Rule::new(RuleKind::Clearance, "Clearance", 1), off];
        assert!(check_rules(&b, &rules).iter().all(|v| v.kind != Kind::Unrouted), "a disabled rule checks nothing");
        let mut only_b = Rule::new(RuleKind::UnRoutedNet, "OnlyB", 1);
        only_b.set_scope1("InNet('B')");
        assert!(check_rules(&b, &[only_b]).iter().all(|v| v.kind != Kind::Unrouted), "a rule for another net leaves this pour alone");
    }

    #[test]
    fn pours_that_do_not_keep_islands_or_have_no_other_copper_of_their_net_are_left_alone() {
        let lonely = || vec![rect(0.0, 0.0, 4.0, 4.0), rect(10.0, 0.0, 14.0, 4.0)];
        // Island removal is on: the pour would drop the piece itself.
        let b = with_items(vec![track(1, Some(NetId(0)), (0.5, 2.0), (3.5, 2.0)), pour(2, "GND", Some(NetId(0)), true, lonely())]);
        assert!(unrouted(&b).is_empty(), "{:?}", unrouted(&b));
        // No net at all.
        let b = with_items(vec![track(1, Some(NetId(0)), (0.5, 2.0), (3.5, 2.0)), pour(2, "GND", None, false, lonely())]);
        assert!(unrouted(&b).is_empty(), "{:?}", unrouted(&b));
        // The net's only copper is the pour itself, so there is nothing to be cut off from yet.
        let b = with_items(vec![pour(2, "GND", Some(NetId(0)), false, lonely())]);
        assert!(unrouted(&b).is_empty(), "{:?}", unrouted(&b));
        // Another net's copper does not make this pour's net active.
        let b = with_items(vec![track(1, Some(NetId(1)), (0.5, 2.0), (3.5, 2.0)), pour(2, "GND", Some(NetId(0)), false, lonely())]);
        assert!(unrouted(&b).is_empty(), "{:?}", unrouted(&b));
    }

    #[test]
    fn every_lonely_piece_and_pour_is_named_once() {
        let b = with_items(vec![
            track(1, Some(NetId(0)), (0.5, 2.0), (3.5, 2.0)),
            pour(2, "", Some(NetId(0)), false, vec![rect(0.0, 0.0, 4.0, 4.0), rect(10.0, 0.0, 14.0, 4.0), rect(20.0, 0.0, 24.0, 4.0)]),
            pour(3, "VCC", Some(NetId(0)), false, vec![rect(30.0, 0.0, 34.0, 4.0)]),
        ]);
        let v = unrouted(&b);
        assert_eq!(v.len(), 3, "{v:?}");
        let ats: Vec<Point> = v.iter().map(|v| v.at).collect();
        assert!(ats.contains(&pt(mm(12.0), mm(2.0))) && ats.contains(&pt(mm(22.0), mm(2.0))) && ats.contains(&pt(mm(32.0), mm(2.0))), "{ats:?}");
        assert_eq!(v.iter().filter(|v| v.message.contains("pour 2 has a piece")).count(), 2, "{v:?}");
        assert!(v.iter().any(|v| v.message.contains("pour \"VCC\"")), "{v:?}");
        assert!(v.iter().all(|v| matches!(&v.items[..], [ItemRef::Item(id)] if *id == Id(if v.at.x > mm(25.0) { 3 } else { 2 }))), "{v:?}");
    }

    #[test]
    fn one_piece_of_a_pour_or_one_joined_to_another_pour_is_not_counted_twice() {
        // Two pieces of the same pour that touch and no other copper are one piece, reported once.
        let b = with_items(vec![
            track(1, Some(NetId(0)), (20.0, 2.0), (23.0, 2.0)),
            pour(2, "GND", Some(NetId(0)), false, vec![rect(0.0, 0.0, 4.0, 4.0), rect(2.0, 0.0, 6.0, 4.0)]),
        ]);
        let v = unrouted(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].at, pt(mm(2.0), mm(2.0)));
        // A piece that touches another pour's fill is copper of its net.
        let b = with_items(vec![
            track(1, Some(NetId(0)), (0.5, 2.0), (3.5, 2.0)),
            pour(2, "A", Some(NetId(0)), false, vec![rect(0.0, 0.0, 4.0, 4.0)]),
            pour(3, "B", Some(NetId(0)), false, vec![rect(2.0, 0.0, 6.0, 4.0)]),
        ]);
        assert!(unrouted(&b).is_empty(), "{:?}", unrouted(&b));
    }

    #[test]
    fn a_pour_whose_net_is_only_on_its_item_is_still_checked() {
        let b = with_items(vec![
            track(1, Some(NetId(0)), (0.5, 2.0), (3.5, 2.0)),
            pcb::Item { id: Id(2), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pour(Pour { name: "GND".into(), layer: Layer::Copper(0), outline: rect(0.0, 0.0, 14.0, 4.0).outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: vec![rect(0.0, 0.0, 4.0, 4.0), rect(10.0, 0.0, 14.0, 4.0)].into(), poured: 0 }) },
        ]);
        let v = unrouted(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].at, pt(mm(12.0), mm(2.0)));
    }

    #[test]
    fn a_cut_off_plane_piece_is_not_told_to_remove_islands_and_clears_when_joined() {
        use coppercraft_model::pcb::{LayerStack, StackKind, StackLayer, Via};
        let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let item = |id, kind| pcb::Item { id: Id(id), origin: None, net: Some(NetId(0)), kind };
        let via = |id, x| item(id, pcb::Kind::Via(Via { at: pt(mm(x), mm(2.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
        let pour = item(2, pcb::Kind::Pour(Pour { name: "GND".into(), layer: Layer::Plane(0), outline: rect(-1.0, -1.0, 14.0, 6.0).outline, net: Some(NetId(0)), order: 0, remove_islands: false, settings: Default::default(), fill: vec![rect(0.0, 0.0, 4.0, 4.0), rect(10.0, 0.0, 14.0, 4.0)].into(), poured: 0 }));
        let mut b = with_items(vec![via(1, 1.0), pour.clone()]);
        b.stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Copper(2), StackKind::Signal)] };
        let found = unrouted(&b);
        assert_eq!(found.len(), 1, "{found:?}");
        let said = &found[0].message;
        assert!(said.contains("via or pad") && !said.contains("island"), "{said}");
        // What the advice says to do clears the report.
        let stack = b.stack.clone();
        let track = item(4, pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(1.0), mm(2.0)), b: pt(mm(12.0), mm(2.0)), width: mm(0.25) });
        let mut b = with_items(vec![via(1, 1.0), pour, via(3, 12.0), track]);
        b.stack = stack;
        assert!(unrouted(&b).is_empty(), "{:?}", unrouted(&b));
    }
}
