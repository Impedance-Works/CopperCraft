//! Via rules: ViasUnderSMD (no via inside an SMD pad) and MaximumViaCount (at most N vias on a
//! net).

use super::*;

/// A RoutingVias rule that allows certain via templates. The smallest and largest sizes stored
/// beside them are not in use, and the import does not read the templates, so it checks nothing.
pub(crate) fn by_template(r: &Rule) -> bool {
    r.kind() == RuleKind::RoutingVias && r.get("USEVIATEMPLATES").and_then(coppercraft_rules::rule::parse_bool) == Some(true)
}

impl Ctx<'_> {
    pub(crate) fn vias(&mut self) {
        self.vias_under_smd();
        self.max_via_count();
    }

    /// Vias whose copper overlaps an SMD pad, where the rule does not allow it (ALLOWED false).
    /// The rule's scope picks the pad, as in Altium: it says nothing about which via.
    fn vias_under_smd(&mut self) {
        if of_kind(self.rules, &RuleKind::ViasUnderSmd).is_empty() {
            return;
        }
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        let mut found = vec![];
        let pads = self.near(|p| p.is_pad && !self.infos[p.info].has_hole());
        for v in &self.objs {
            let vi = &self.infos[v.info];
            if vi.kind != ObjectKind::Via {
                continue;
            }
            for p in pads.at(v.layer, v.geo.bbox).into_iter().map(|j| &self.objs[j]) {
                let pi = &self.infos[p.info];
                let Some(rule) = applicable(self.rules, &RuleKind::ViasUnderSmd, pi, None) else { continue };
                if rule.get("ALLOWED").and_then(coppercraft_rules::rule::parse_bool) == Some(true) {
                    continue;
                }
                // The geometry distance is zero when a via is contained by a polygonal pad.
                if distance(&v.geo, &p.geo).0 > 0.0 || !seen.insert((v.owner, p.owner)) {
                    continue;
                }
                let c = v.geo.core;
                let message = format!("{}: via {} lies under SMD {}; move the via out from under the pad, or allow vias under SMD", label(rule, ""), v.key, p.key);
                found.push(Violation { kind: Kind::ViaUnderSmd, message, at: pt((c.min.x + c.max.x) / 2, (c.min.y + c.max.y) / 2), items: vec![v.key.clone(), p.key.clone()] });
            }
        }
        self.out.extend(found);
    }

    /// Nets with more vias than their MaximumViaCount rule's LIMIT.
    fn max_via_count(&mut self) {
        if of_kind(self.rules, &RuleKind::MaximumViaCount).is_empty() {
            return;
        }
        let mut per_net: HashMap<NetId, Vec<usize>> = HashMap::new();
        let mut counted: HashSet<usize> = HashSet::new();
        for (i, o) in self.objs.iter().enumerate() {
            let (Some(net), ObjectKind::Via) = (o.net, self.infos[o.info].kind) else { continue };
            if !counted.insert(o.owner) {
                continue;
            }
            per_net.entry(net).or_default().push(i);
        }
        let mut nets: Vec<(NetId, Vec<usize>)> = per_net.into_iter().collect();
        nets.sort_by_key(|(_, list)| list[0]);
        let mut found = vec![];
        for (net, list) in nets {
            let first = &self.objs[list[0]];
            let Some(rule) = applicable(self.rules, &RuleKind::MaximumViaCount, &self.infos[first.info], None) else { continue };
            // unverified key: no corpus sample
            let Some(limit) = rule.get("LIMIT").and_then(|v| v.trim().parse::<usize>().ok()) else { continue };
            if list.len() <= limit {
                continue;
            }
            let name = self.board.net_name(net).unwrap_or("?");
            let c = self.objs[list[limit]].geo.core;
            let message = format!("{}: net {name} has {} vias, the rule allows {limit}; remove {} or raise the limit", label(rule, ""), list.len(), list.len() - limit);
            let items = list.iter().map(|&i| self.objs[i].key.clone()).collect();
            found.push(Violation { kind: Kind::ViaCount, message, at: pt((c.min.x + c.max.x) / 2, (c.min.y + c.max.y) / 2), items });
        }
        self.out.extend(found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(rules: Vec<Rule>) -> Board {
        let c = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
        let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        Board { outline, nets: vec![Net { name: "A".into() }], rules, ..Default::default() }
    }

    fn via(id: u64, x: f64, y: f64) -> Item {
        Item { id: Id(id), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Via(Via { at: pt(mm(x), mm(y)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) }
    }

    fn found(b: &Board, kind: Kind) -> Vec<String> {
        check(b).into_iter().filter(|v| v.kind == kind).map(|v| v.message).collect()
    }

    #[test]
    fn a_via_inside_an_smd_pad_breaks_a_rule_that_forbids_it() {
        let mut rule = Rule::new(RuleKind::ViasUnderSmd, "ViasUnderSMD", 1);
        rule.set("ALLOWED", "FALSE");
        let mut b = board(vec![rule]);
        let pad = Pad { name: "1".into(), at: pt(mm(10.0), mm(10.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.5), mm(1.5)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        b.items.push(Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pad(pad) }.into());
        b.items.push(via(2, 5.0, 5.0).into());
        assert!(found(&b, Kind::ViaUnderSmd).is_empty());
        b.items.push(via(3, 10.0, 10.0).into());
        let v = found(&b, Kind::ViaUnderSmd);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("lies under SMD"), "{}", v[0]);
        b.rules[0].set("ALLOWED", "TRUE");
        assert!(found(&b, Kind::ViaUnderSmd).is_empty());
        for allowed in ["1", "T"] {
            b.rules[0].set("ALLOWED", allowed);
            assert!(found(&b, Kind::ViaUnderSmd).is_empty(), "{allowed}");
        }
        for allowed in ["0", "F"] {
            b.rules[0].set("ALLOWED", allowed);
            assert_eq!(found(&b, Kind::ViaUnderSmd).len(), 1, "{allowed}");
        }
    }

    #[test]
    fn via_template_flag_accepts_the_other_spellings_of_true() {
        let rule = |v: &str| {
            let mut r = Rule::new(RuleKind::RoutingVias, "Vias", 1);
            r.set("USEVIATEMPLATES", v);
            r
        };
        for v in ["TRUE", "1", "T", "true"] {
            assert!(by_template(&rule(v)), "{v}");
        }
        for v in ["FALSE", "0", "F", "false"] {
            assert!(!by_template(&rule(v)), "{v}");
        }
    }

    /// Altium: the scope "defines which SMD pad objects are targeted", and the rule "cannot check
    /// that a specific via is being used".
    #[test]
    fn the_scope_of_vias_under_smd_picks_the_pad() {
        let smd = |x: f64| Pad { name: "1".into(), at: pt(mm(x), 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.5), mm(1.5)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        let part = |name: &str, x: f64| Component {
            part: Default::default(),
            id: Id(0),
            origin: None,
            designator: name.into(),
            placement: coppercraft_model::geom::BoardPlacement { at: pt(mm(x), mm(10.0)), rotation: 0.0, mirror: false },
            footprint: coppercraft_model::pcb::Footprint { name: "X".into(), description: String::new(), items: vec![Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pad(smd(0.0)) }], bodies: vec![] },
            params: vec![],
            unique_id: String::new(),
            locked: false,
        };
        let rule = |name: &str, priority, scope: &str, allowed: &str| {
            let mut r = Rule::new(RuleKind::ViasUnderSmd, name, priority);
            r.set_scope1(scope);
            r.set("ALLOWED", allowed);
            r
        };
        let mut b = board(vec![rule("Bga", 1, "InComponent('IC1')", "TRUE"), rule("Rest", 2, "All", "FALSE")]);
        b.components = vec![part("IC1", 5.0).into(), part("R1", 15.0).into()];
        b.items = vec![via(2, 5.0, 10.0).into(), via(3, 15.0, 10.0).into()];
        let v = found(&b, Kind::ViaUnderSmd);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("Rest") && v[0].contains("Pad R1-1"), "{}", v[0]);
        // The same scope the other way round: only IC1 forbids it.
        b.rules = vec![rule("Bga", 1, "InComponent('IC1')", "FALSE"), rule("Rest", 2, "All", "TRUE")];
        let v = found(&b, Kind::ViaUnderSmd);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("Pad IC1-1"), "{}", v[0]);
    }

    #[test]
    fn vias_are_grouped_and_reported_by_net_in_board_order() {
        let mut rule = Rule::new(RuleKind::MaximumViaCount, "MaximumViaCount", 1);
        rule.set("LIMIT", "1");
        let mut b = board(vec![rule]);
        b.nets = ["A", "B", "C"].map(|n| Net { name: n.into() }).to_vec();
        let on_net = |id, x, net| {
            let mut v = via(id, x, 3.0);
            v.net = Some(NetId(net));
            v
        };
        b.items = vec![on_net(1, 2.0, 2), on_net(2, 4.0, 1), on_net(3, 6.0, 2), on_net(4, 8.0, 0), on_net(5, 10.0, 1), on_net(6, 12.0, 0)].into_iter().map(Into::into).collect();
        let v = found(&b, Kind::ViaCount);
        assert_eq!(v.len(), 3, "{v:?}");
        assert!(v[0].contains("net C has 2 vias") && v[1].contains("net B has 2 vias") && v[2].contains("net A has 2 vias"), "{v:?}");
    }

    #[test]
    fn a_net_with_more_vias_than_the_limit_is_flagged() {
        let mut rule = Rule::new(RuleKind::MaximumViaCount, "MaximumViaCount", 1);
        rule.set("LIMIT", "2");
        let mut b = board(vec![rule]);
        b.items = vec![via(1, 3.0, 3.0).into(), via(2, 6.0, 3.0).into()];
        assert!(found(&b, Kind::ViaCount).is_empty());
        b.items.push(via(3, 9.0, 3.0).into());
        let v = found(&b, Kind::ViaCount);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("net A has 3 vias, the rule allows 2"), "{}", v[0]);
    }
}
