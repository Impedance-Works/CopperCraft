//! Checks of the board's state against its electrical and routing rules: pours whose fill is
//! out of date or that are shelved (UnpouredPolygon), pads on a net that nothing connects to (UnConnectedPin) and
//! routing on a layer the net may not use (RoutingLayers); and, outside DRC, acute corners.

use super::*;
use coppercraft_rules::values::{LayerWidths, Width};

/// Altium names layers in RoutingLayers keys without the case and spacing it shows
/// ("TOP LAYER", "TOPLAYER", "Mid-Layer 1"): compare letters and digits only.
pub(crate) fn layer_key(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect()
}

/// The value `list` (by layer, as the rule writes it) has for the layer rules call `layer`
/// ([`coppercraft_model::copper::rule_layers`]).
pub(crate) fn on_layer<'l, T>(list: &'l [(String, T)], layer: Option<&String>) -> Option<&'l T> {
    let layer = layer?;
    list.iter().find(|(l, _)| layer_key(l) == *layer).map(|(_, v)| v)
}

/// A Width rule's limits on the layer rules call `layer`: its own there, each one it leaves out
/// from the whole rule, which is how Altium writes one that is the same.
pub(crate) fn width_there(w: &Width, layer: Option<&String>) -> LayerWidths {
    let own = on_layer(&w.layers, layer).cloned().unwrap_or_default();
    LayerWidths { min: own.min.or(w.limits.min), preferred: own.preferred.or(w.limits.preferred), max: own.max.or(w.limits.max) }
}

impl Ctx<'_> {
    pub(crate) fn routing(&mut self, board: &Board) {
        self.unpoured(board);
        self.polygon_connect(board);
        self.unconnected_pins();
        self.routing_layers();
    }

    /// Pours out of date: what they were poured from changed (their outline, rules or the copper
    /// around them), or they were never poured. coppercraft-pour compares stored hashes, so this never
    /// pours. Altium's rule may allow modified pours (ALLOWMODIFIED).
    fn unpoured(&mut self, board: &Board) {
        if of_kind(self.rules, &RuleKind::ModifiedPolygon).is_empty() {
            return;
        }
        for id in coppercraft_pour::stale(board) {
            let Some(item) = board.items.iter().find(|i| i.id == id) else { continue };
            let pcb::Kind::Pour(p) = &item.kind else { continue };
            let info = self.info(item, None);
            let Some(rule) = applicable(self.rules, &RuleKind::ModifiedPolygon, &info, None) else { continue };
            if rule.get("ALLOWMODIFIED").and_then(coppercraft_rules::rule::parse_bool) == Some(true) {
                continue;
            }
            let what = if p.fill.is_empty() { "has not been poured" } else { "is out of date: the copper around it changed since it was poured" };
            let name = if p.name.is_empty() { id.0.to_string() } else { format!("{:?}{}", p.name, coppercraft_pour::same_name_extra(board, item, p)) };
            let message = format!("{}: pour {name} {what}; repour it (T,G,A or pcb.pour.repour)", label(rule, ""));
            let at = p.outline.first().copied().unwrap_or_default();
            self.out.push(Violation { kind: Kind::UnpouredPolygon, message, at, items: vec![ItemRef::Item(id)] });
        }
        // Shelved pours are not copper: no other check sees them. Like Altium, the rule reports
        // them unless it allows shelved polygons (ALLOWSHELVED).
        for item in &board.shelved {
            let pcb::Kind::Pour(p) = &item.kind else { continue };
            let info = self.info(item, None);
            let Some(rule) = applicable(self.rules, &RuleKind::ModifiedPolygon, &info, None) else { continue };
            if rule.get("ALLOWSHELVED").and_then(coppercraft_rules::rule::parse_bool) == Some(true) {
                continue;
            }
            let name = if p.name.is_empty() { item.id.0.to_string() } else { format!("{:?}{}", p.name, coppercraft_pour::same_name_extra(board, item, p)) };
            let message = format!("{}: pour {name} is shelved; unshelve it (pcb.tools.polygon_pours.restore_selected) or allow shelved polygons in the rule", label(rule, ""));
            let at = p.outline.first().copied().unwrap_or_default();
            self.out.push(Violation { kind: Kind::UnpouredPolygon, message, at, items: vec![ItemRef::Item(item.id)] });
        }
    }

    /// Pads on a net with no other copper touching them, on any of their layers.
    fn unconnected_pins(&mut self) {
        if of_kind(self.rules, &RuleKind::UnConnectedPin).is_empty() {
            return;
        }
        let mut idx: Vec<usize> = (0..self.objs.len()).filter(|&i| self.objs[i].net.is_some()).collect();
        idx.sort_by_key(|&i| (self.objs[i].layer, self.objs[i].geo.bbox.min.x));
        let mut touched: HashSet<usize> = HashSet::new();
        for (a, &i) in idx.iter().enumerate() {
            let oi = &self.objs[i];
            for &j in &idx[a + 1..] {
                let oj = &self.objs[j];
                if oj.layer != oi.layer || oj.geo.bbox.min.x > oi.geo.bbox.max.x + TOUCH as Coord {
                    break;
                }
                if oi.net != oj.net || oi.owner == oj.owner || !(oi.is_pad || oj.is_pad) || !oi.geo.bbox.inflate(1).intersects(&oj.geo.bbox) {
                    continue;
                }
                if distance(&oi.geo, &oj.geo).0 <= TOUCH {
                    touched.extend([oi.owner, oj.owner]);
                }
            }
        }
        let mut seen: HashSet<usize> = HashSet::new();
        let mut found = vec![];
        for o in &self.objs {
            if !o.is_pad || o.net.is_none() || touched.contains(&o.owner) || !seen.insert(o.owner) {
                continue;
            }
            let Some(rule) = applicable(self.rules, &RuleKind::UnConnectedPin, &self.infos[o.info], None) else { continue };
            let net = self.infos[o.info].net.clone().unwrap_or_default();
            let message = format!("{}: {} is on net {net} but no track, via or pour reaches it; route it (pcb.route) or take it off the net", label(rule, ""), o.key);
            let c = o.geo.core;
            found.push(Violation { kind: Kind::UnconnectedPin, message, at: pt((c.min.x + c.max.x) / 2, (c.min.y + c.max.y) / 2), items: vec![o.key.clone()] });
        }
        self.out.extend(found);
    }

    /// Tracks and arcs on a copper layer their RoutingLayers rule turns off. Layers the rule does
    /// not name stay allowed.
    fn routing_layers(&mut self) {
        if of_kind(self.rules, &RuleKind::RoutingLayers).is_empty() {
            return;
        }
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        let mut found = vec![];
        for o in &self.objs {
            let info = &self.infos[o.info];
            if !matches!(info.kind, ObjectKind::Track | ObjectKind::Arc) || !seen.insert((o.owner, o.layer)) {
                continue;
            }
            let Some(rule) = applicable(self.rules, &RuleKind::RoutingLayers, info, None) else { continue };
            let RuleValues::RoutingLayers(rl) = rule.values() else { continue };
            if on_layer(&rl.layers, self.rule_layers[o.layer].as_ref()) != Some(&false) {
                continue;
            }
            let name = self.layer_label(o.layer);
            let message = format!("{}: {} is routed on {name}, which this rule does not allow; move it to an allowed layer or allow {name} in the rule", label(rule, ""), o.key);
            let at = o.geo.segs.first().map_or(o.geo.core.min, |s| s.0);
            found.push(Violation { kind: Kind::RoutingLayer, message, at, items: vec![o.key.clone()] });
        }
        self.out.extend(found);
    }
}

/// Acute corners (acid traps): two tracks of one net on one layer that meet at an end at less than
/// 90 degrees, where etchant pools and can eat the copper. Not part of [`check`]: Altium has no such
/// rule, so it is advice in design.check rather than a DRC error.
pub fn acute_angles(board: &Board) -> Vec<Violation> {
    let mut ends: HashMap<(u8, i64, i64, Option<NetId>), Vec<(Id, f64, f64)>> = HashMap::new();
    for i in &board.items {
        let pcb::Kind::Track { layer, a, b, .. } = &i.kind else { continue };
        let Layer::Copper(l) = layer else { continue };
        if a == b {
            continue;
        }
        for (p, q) in [(a, b), (b, a)] {
            let (dx, dy) = ((q.x - p.x) as f64, (q.y - p.y) as f64);
            let len = dx.hypot(dy);
            ends.entry((*l, p.x, p.y, i.net)).or_default().push((i.id, dx / len, dy / len));
        }
    }
    let mut keys: Vec<_> = ends.keys().copied().collect();
    keys.sort();
    let mut out = vec![];
    for k in keys {
        let list = &ends[&k];
        for (n, &(ia, ax, ay)) in list.iter().enumerate() {
            for &(ib, bx, by) in &list[n + 1..] {
                let angle = (ax * bx + ay * by).clamp(-1.0, 1.0).acos().to_degrees();
                if angle < 89.5 {
                    let message = format!("items {} and {} meet at {angle:.0} degrees: an acute corner traps etchant; make it 90 degrees or more (two 45-degree bends)", ia.0, ib.0);
                    out.push(Violation { kind: Kind::AcuteAngle, message, at: pt(k.1, k.2), items: vec![ItemRef::Item(ia), ItemRef::Item(ib)] });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(rule: Rule) -> Board {
        let c = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
        let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        Board { outline, nets: vec![Net { name: "A".into() }], rules: vec![rule], ..Default::default() }
    }

    fn track(id: u64, layer: Layer, a: Point, b: Point) -> Item {
        Item { id: Id(id), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Track { layer, a, b, width: mm(0.25) } }
    }

    fn kinds(b: &Board) -> Vec<Kind> {
        check(b).into_iter().map(|v| v.kind).collect()
    }

    #[test]
    fn a_pour_never_poured_or_out_of_date_is_unpoured() {
        let mut b = board(Rule::new(RuleKind::ModifiedPolygon, "UnpouredPolygon", 1));
        let outline = vec![pt(mm(2.0), mm(2.0)), pt(mm(18.0), mm(2.0)), pt(mm(18.0), mm(18.0)), pt(mm(2.0), mm(18.0))];
        let pour = Pour { name: "GND".into(), layer: Layer::Copper(0), outline, net: Some(NetId(0)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
        b.items.push(Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pour(pour) }.into());
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::UnpouredPolygon]);
        assert!(v[0].message.contains("has not been poured"), "{}", v[0].message);
        coppercraft_pour::repour_all(&mut b).unwrap();
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        // A rule that allows modified pours lets it pass.
        let pcb::Kind::Pour(p) = &mut b.items[0].kind else { unreachable!() };
        p.fill.clear();
        for allowed in ["TRUE", "T", "1", " t "] {
            b.rules[0].set("ALLOWMODIFIED", allowed);
            assert!(kinds(&b).is_empty(), "{allowed}");
        }
    }

    #[test]
    fn a_shelved_pour_is_not_copper_and_the_rule_reports_it_unless_allowed() {
        let mut b = board(Rule::new(RuleKind::ModifiedPolygon, "UnpouredPolygon", 1));
        b.nets.push(Net { name: "B".into() });
        let outline = vec![pt(mm(2.0), mm(2.0)), pt(mm(18.0), mm(2.0)), pt(mm(18.0), mm(18.0)), pt(mm(2.0), mm(18.0))];
        let pour = Pour { name: "GND".into(), layer: Layer::Copper(0), outline, net: Some(NetId(0)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
        b.items.push(Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pour(pour) }.into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        // A track of another net across the shelved pour's old fill is neither a short nor too close.
        b.shelved.push(b.items.remove(0));
        let mut t = track(2, Layer::Copper(0), pt(mm(5.0), mm(10.0)), pt(mm(15.0), mm(10.0)));
        t.net = Some(NetId(1));
        b.items.push(t.into());
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::UnpouredPolygon], "{v:?}");
        assert!(v[0].message.contains("shelved"), "{}", v[0].message);
        for allowed in ["TRUE", "T", "1", " t "] {
            b.rules[0].set("ALLOWSHELVED", allowed);
            assert!(kinds(&b).is_empty(), "{allowed}: {:?}", check(&b));
        }
    }

    #[test]
    fn a_pad_on_a_net_with_nothing_reaching_it_is_unconnected() {
        let mut b = board(Rule::new(RuleKind::UnConnectedPin, "UnConnectedPin", 1));
        let pad = Pad { name: "1".into(), at: pt(mm(5.0), mm(5.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        b.items.push(Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pad(pad) }.into());
        let v = check(&b);
        assert_eq!(kinds(&b), vec![Kind::UnconnectedPin]);
        assert!(v[0].message.contains("is on net A") && !v[0].message.contains(", net A"), "{}", v[0].message);
        b.items.push(track(2, Layer::Copper(0), pt(mm(5.0), mm(5.0)), pt(mm(9.0), mm(5.0))).into());
        assert!(kinds(&b).is_empty());
    }

    #[test]
    fn copper_of_another_net_does_not_connect_a_pad() {
        let mut b = board(Rule::new(RuleKind::UnConnectedPin, "UnConnectedPin", 1));
        b.nets.push(Net { name: "B".into() });
        let pad = Pad { name: "1".into(), at: pt(mm(5.0), mm(5.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        b.items.push(Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pad(pad) }.into());
        let mut other = track(2, Layer::Copper(0), pt(mm(5.0), mm(5.0)), pt(mm(9.0), mm(5.0)));
        other.net = Some(NetId(1));
        b.items.push(other.into());
        let v = check(&b);
        assert!(v.iter().any(|v| v.kind == Kind::Short), "{v:?}");
        assert!(v.iter().any(|v| v.kind == Kind::UnconnectedPin && v.items == [ItemRef::Item(Id(1))]), "{v:?}");
        b.items.push(track(3, Layer::Copper(0), pt(mm(5.0), mm(5.0)), pt(mm(5.0), mm(9.0))).into());
        let v = check(&b);
        assert!(v.iter().all(|v| v.kind != Kind::UnconnectedPin), "{v:?}");
    }

    #[test]
    fn tracks_meeting_at_an_acute_angle_are_advice_not_drc() {
        let mut b = board(Rule::new(RuleKind::Clearance, "Clearance", 1));
        b.items.push(track(1, Layer::Copper(0), pt(mm(5.0), mm(5.0)), pt(mm(10.0), mm(5.0))).into());
        b.items.push(track(2, Layer::Copper(0), pt(mm(10.0), mm(5.0)), pt(mm(10.0), mm(10.0))).into());
        assert!(acute_angles(&b).is_empty());
        b.items.push(track(3, Layer::Copper(0), pt(mm(10.0), mm(5.0)), pt(mm(6.0), mm(3.0))).into());
        let v = acute_angles(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].kind.severity(), "warning");
        assert!(v[0].message.contains("items 1 and 3"), "{}", v[0].message);
        assert!(!kinds(&b).contains(&Kind::AcuteAngle));
    }

    #[test]
    fn routing_on_a_layer_the_rule_turns_off() {
        let mut r = Rule::new(RuleKind::RoutingLayers, "RoutingLayers", 1);
        r.set_values(&RuleValues::RoutingLayers(coppercraft_rules::values::RoutingLayers { layers: vec![("TOP LAYER".into(), true), ("BOTTOM LAYER".into(), false)] }));
        let mut b = board(r);
        b.items.push(track(1, Layer::Copper(0), pt(mm(5.0), mm(5.0)), pt(mm(9.0), mm(5.0))).into());
        assert!(kinds(&b).is_empty());
        b.items.push(track(2, Layer::Copper(1), pt(mm(9.0), mm(5.0)), pt(mm(9.0), mm(9.0))).into());
        assert_eq!(kinds(&b), vec![Kind::RoutingLayer]);
    }
}
