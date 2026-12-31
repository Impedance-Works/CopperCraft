//! Vias cut off from their net: the unrouted check compares pads, so a stitching via that lost its
//! plane or pour, or vias joined only to each other and to copper with no pad, need their own.

use super::*;

/// One group of joined copper that holds vias and no pad.
pub(crate) struct Stranded {
    violation: Violation,
    /// Its tracks and arcs, which the antenna check may name already.
    routing: Vec<ItemRef>,
}

impl Ctx<'_> {
    /// Finds the copper of a net that has vias and no pad of it, after [`Ctx::connected`]. A net with
    /// no pad anywhere has nothing to reach, so nothing of it counts.
    pub(crate) fn find_stranded(&mut self, board: &Board, uf: &mut Uf) {
        let mut held: HashSet<usize> = HashSet::new();
        let mut with_pads: HashSet<NetId> = HashSet::new();
        for (i, o) in self.objs.iter().enumerate() {
            if let (true, Some(net)) = (o.is_pad, o.net) {
                held.insert(uf.find(i));
                with_pads.insert(net);
            }
        }
        // The vias of each group without a pad, one object for each, groups in object order.
        let mut groups: Vec<(usize, NetId, Vec<usize>)> = vec![];
        let mut at: HashMap<usize, usize> = HashMap::new();
        let mut last = None;
        for (i, o) in self.objs.iter().enumerate() {
            let Some(net) = o.net else { continue };
            if self.infos[o.info].kind != ObjectKind::Via || last == Some(o.owner) {
                continue;
            }
            last = Some(o.owner);
            let root = uf.find(i);
            if held.contains(&root) || !with_pads.contains(&net) {
                continue;
            }
            let k = *at.entry(root).or_insert_with(|| {
                groups.push((root, net, vec![]));
                groups.len() - 1
            });
            groups[k].2.push(i);
        }
        if groups.is_empty() {
            return;
        }
        // What else each of those groups holds.
        let mut rest: HashMap<usize, (bool, Vec<ItemRef>)> = HashMap::new();
        for (i, o) in self.objs.iter().enumerate() {
            let kind = self.infos[o.info].kind;
            if o.net.is_some() && kind != ObjectKind::Via && at.contains_key(&uf.find(i)) {
                let e = rest.entry(uf.find(i)).or_default();
                e.0 = true;
                if matches!(kind, ObjectKind::Track | ObjectKind::Arc) {
                    e.1.push(o.key.clone());
                }
            }
        }
        for (root, net, vias) in groups {
            let (copper, routing) = rest.remove(&root).unwrap_or_default();
            let head = &self.objs[vias[0]];
            let Some(rule) = applicable(self.rules, &RuleKind::UnRoutedNet, &self.infos[head.info], None) else { continue };
            let name = board.net_name(net).unwrap_or("?");
            let more = vias.len() - 1;
            let what = match (more, copper) {
                (0, false) => format!("{} touches no other copper of the net", head.key),
                (0, true) => format!("{} and the copper joined to it reach no pad of the net", head.key),
                _ => format!("{} and {more} more via(s) are joined to each other but to no pad of the net", head.key),
            };
            let fix = "join it to the net's copper with a track or a pour (then repour), or delete it";
            let message = format!("{}: net {name}: {what}; {fix}", label(rule, ""));
            let items = vias.iter().map(|&i| self.objs[i].key.clone()).collect();
            let violation = Violation { kind: Kind::Unrouted, message, at: head.geo.bbox.centre(), items };
            self.stranded.push(Stranded { violation, routing });
        }
    }

    /// Reports what [`Ctx::find_stranded`] found, but for copper with a track the antenna check has
    /// listed: that is the same fault.
    pub(crate) fn report_stranded(&mut self) {
        let stranded = std::mem::take(&mut self.stranded);
        if stranded.is_empty() {
            return;
        }
        let stubs: HashSet<&ItemRef> = self.out.iter().filter(|v| v.kind == Kind::NetAntenna).flat_map(|v| &v.items).collect();
        let found: Vec<Violation> = stranded.into_iter().filter(|s| !s.routing.iter().any(|r| stubs.contains(r))).map(|s| s.violation).collect();
        self.out.extend(found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::pcb::{Hole, LayerStack, StackKind, StackLayer};

    fn square(from: f64, to: f64) -> Vec<Point> {
        vec![pt(mm(from), mm(from)), pt(mm(to), mm(from)), pt(mm(to), mm(to)), pt(mm(from), mm(to))]
    }

    /// A 20 mm board of `layers` with an SMD pad of net A on top at 10, 10.
    fn board(layers: &[Layer]) -> Board {
        let c = square(0.0, 20.0);
        let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        let sl = |&layer: &Layer| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind: if matches!(layer, Layer::Plane(_)) { StackKind::Plane } else { StackKind::Signal }, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let mut b = Board { outline, nets: vec![Net { name: "A".into() }, Net { name: "B".into() }], stack: LayerStack { layers: layers.iter().map(sl).collect() }, ..Default::default() };
        let pad = Pad { name: "1".into(), at: pt(mm(10.0), mm(10.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        put(&mut b, 1, 0, pcb::Kind::Pad(pad));
        b
    }

    const TWO: [Layer; 2] = [Layer::Copper(0), Layer::Copper(1)];

    fn put(b: &mut Board, id: u64, net: u32, kind: pcb::Kind) {
        b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(net)), kind }.into());
    }

    fn via(b: &mut Board, id: u64, x: f64, y: f64, to: Layer) {
        let v = Via { at: pt(mm(x), mm(y)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to, mask: Default::default() };
        put(b, id, 0, pcb::Kind::Via(v));
    }

    fn track(b: &mut Board, id: u64, layer: Layer, a: (f64, f64), z: (f64, f64)) {
        put(b, id, 0, pcb::Kind::Track { layer, a: pt(mm(a.0), mm(a.1)), b: pt(mm(z.0), mm(z.1)), width: mm(0.25) });
    }

    fn pour(b: &mut Board, id: u64, net: u32, layer: Layer, outline: Vec<Point>) {
        let p = Pour { name: String::new(), layer, outline, net: Some(NetId(net)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
        put(b, id, net, pcb::Kind::Pour(p));
    }

    fn open(b: &Board) -> Vec<Violation> {
        check(b).into_iter().filter(|v| v.kind == Kind::Unrouted).collect()
    }

    fn items(v: &Violation) -> Vec<String> {
        v.items.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_via_that_touches_nothing_of_its_net_is_unrouted() {
        let mut b = board(&TWO);
        via(&mut b, 2, 5.0, 5.0, Layer::Copper(1));
        let v = open(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!((items(&v[0]), v[0].at), (vec!["item 2".to_string()], pt(mm(5.0), mm(5.0))));
        assert!(v[0].message.contains("net A") && v[0].message.contains("touches no other copper") && v[0].message.contains("delete it"), "{}", v[0].message);
        assert!(ratsnest(&b).is_empty() && open_nets(&b).is_none(), "no pad is cut off");
        // A track to the pad joins it.
        track(&mut b, 3, Layer::Copper(0), (5.0, 5.0), (10.0, 10.0));
        assert!(open(&b).is_empty(), "{:?}", open(&b));
    }

    #[test]
    fn a_stitching_via_cut_off_from_its_pour_is_unrouted() {
        let mut b = board(&TWO);
        pour(&mut b, 2, 0, Layer::Copper(0), square(2.0, 18.0));
        via(&mut b, 3, 5.0, 5.0, Layer::Copper(1));
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(open(&b).is_empty(), "{:?}", open(&b));
        let pcb::Kind::Pour(p) = &mut b.items[1].kind else { unreachable!() };
        p.fill = Default::default();
        assert_eq!(open(&b).len(), 1, "{:?}", open(&b));
        b.rules = vec![Rule::new(RuleKind::Clearance, "Clearance", 1)];
        assert!(check_rules(&b, &b.rules).iter().all(|v| v.kind != Kind::Unrouted), "no UnRoutedNet rule, no check");
    }

    #[test]
    fn vias_joined_only_to_each_other_or_to_copper_with_no_pad_are_listed_once() {
        let mut b = board(&TWO);
        via(&mut b, 2, 5.0, 5.0, Layer::Copper(1));
        via(&mut b, 3, 5.4, 5.0, Layer::Copper(1));
        let v = open(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(items(&v[0]), ["item 2", "item 3"]);
        assert!(v[0].message.contains("1 more via(s)"), "{}", v[0].message);
        // A pour of the net that reaches no pad does not save them.
        pour(&mut b, 4, 0, Layer::Copper(1), square(2.0, 8.0));
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert_eq!(open(&b).len(), 1, "{:?}", open(&b));
    }

    #[test]
    fn a_stub_the_antenna_check_lists_is_not_listed_again() {
        let mut b = board(&TWO);
        via(&mut b, 2, 5.0, 5.0, Layer::Copper(1));
        track(&mut b, 3, Layer::Copper(1), (5.0, 5.0), (7.0, 5.0));
        let v = open(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("reach no pad"), "{}", v[0].message);
        b.rules = effective_rules(&b);
        b.rules.push(Rule::new(RuleKind::NetAntennae, "NetAntennae", 1));
        let kinds: Vec<Kind> = check(&b).into_iter().map(|v| v.kind).filter(|k| matches!(k, Kind::Unrouted | Kind::NetAntenna)).collect();
        assert_eq!(kinds, [Kind::NetAntenna]);
    }

    /// Stitching on a net that has no pad anywhere has nothing to reach.
    #[test]
    fn a_net_without_pads_has_nothing_to_reach() {
        let mut b = board(&TWO);
        b.items.remove(0);
        via(&mut b, 2, 5.0, 5.0, Layer::Copper(1));
        via(&mut b, 3, 15.0, 5.0, Layer::Copper(1));
        assert!(open(&b).is_empty(), "{:?}", open(&b));
    }

    #[test]
    fn a_blind_via_reaches_only_its_own_layers() {
        let layers = [Layer::Copper(0), Layer::Copper(1), Layer::Copper(2)];
        for (to, cut) in [(Layer::Copper(1), 1), (Layer::Copper(2), 0)] {
            let mut b = board(&layers);
            pour(&mut b, 2, 0, Layer::Copper(2), square(2.0, 18.0));
            // A plated pad joins the pour to the net's pads.
            let hole = Some(Hole { diameter: mm(0.5), slot: None, plated: true });
            put(&mut b, 3, 0, pcb::Kind::Pad(Pad { name: "2".into(), at: pt(mm(12.0), mm(12.0)), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole, net: Some(NetId(0)) }));
            track(&mut b, 4, Layer::Copper(0), (10.0, 10.0), (12.0, 12.0));
            via(&mut b, 5, 5.0, 5.0, to);
            coppercraft_pour::repour_all(&mut b).unwrap();
            assert_eq!(open(&b).len(), cut, "{to:?}: {:?}", open(&b));
        }
    }

    /// A via on an internal plane, joined directly or by a relief, and one in a split of another net.
    #[test]
    fn a_via_is_joined_by_its_plane_unless_a_split_cuts_it_off() {
        let layers = [Layer::Copper(0), Layer::Plane(0), Layer::Copper(1)];
        for style in ["Relief", "Direct"] {
            let mut b = board(&layers);
            let mut r = Rule::new(RuleKind::PlaneConnect, "Plane", 1);
            r.set("PLANECONNECTSTYLE", style);
            b.rules = effective_rules(&b);
            b.rules.push(r);
            pour(&mut b, 2, 0, Layer::Plane(0), square(1.0, 19.0));
            via(&mut b, 3, 10.0, 10.0, Layer::Copper(1));
            via(&mut b, 4, 5.0, 5.0, Layer::Copper(1));
            coppercraft_pour::repour_all(&mut b).unwrap();
            assert!(open(&b).is_empty(), "{style}: {:?}", open(&b));
            pour(&mut b, 5, 1, Layer::Plane(0), square(3.0, 7.0));
            coppercraft_pour::repour_all(&mut b).unwrap();
            let v = open(&b);
            assert_eq!(v.iter().map(items).collect::<Vec<_>>(), [["item 4"]], "{style}: {v:?}");
        }
    }
}
